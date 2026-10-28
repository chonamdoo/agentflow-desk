# 1단계 차단 설계 공백 처분 추천안 (§18.2 G2–G11·G15·G17 + 신규 G19–G24)

상태: **r2 (r1 + 리뷰 C·D 반영, 채택)**. 사용자 승인("다 되면 추천대로 시작해")에 따라 정본 §4.3·§5·§6·§7.1·§7.2·§7.3·§9·§13·§16·§18·§20·§21과 AGENTS.md(INV-3·L21·L23·L29·L34)에 반영했고(설계 v2.3), 이 문서는 근거 기록으로 남는다. 사용자가 아직 정하지 않은 것은 **D15·D19** 두 건이며 잠정 기본값을 적용했다(§"결정").
입력: r1, 적대적 리뷰 C(GPT-6.1-sol, 15건)·D(Fable 5.1, 17건 + D6–D14), 설계 v2.2, 대응표 `docs/regression-ledger/v2-mapping.md`, 원장·guard 원문 `references/v1@b421c977/`(읽기 전용), `AGENTS.md`. 리뷰 지적은 전부 원문(원장 줄·guard 소스·설계 줄)과 **이 컨테이너의 실측**으로 다시 확인했고 처분표는 끝에 있다(r1의 A·B 처분표 유지). `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

**r2에서 실측한 환경 사실**(리뷰 C6·D 머리말 재확인): `git version 2.43.0`, `python3` 기본 3.13.17(`/usr/bin/python3.11`·`3.12`·`3.13` 존재), `uv 0.11.32`, `unshare -r`·`-rm` 성공, Landlock `landlock_create_ruleset(NULL,0,VERSION)` = **ABI 7**(kernel 6.18), uid 0. 전역 git config에 `commit.gpgsign=true`·`gpg.ssh.program=/tmp/code-sign`. scratchpad(저장소 밖) 실험: ① `GIT_CONFIG_GLOBAL`의 `filter.x.smudge` + 트리 안 `.gitattributes`로 `-c core.hooksPath=/dev/null`인 `worktree add --detach`의 파일 내용이 blob과 달라지고 `HEAD^{tree}`는 불변, `GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1`이 막음(D3 재현). ② `git replace` 뒤 `worktree add --detach <good>`가 evil 트리를 꺼내고 `GIT_NO_REPLACE_OBJECTS=1`이 막음(G19 유효). ③ `pack-refs --all` 뒤 `branch -D <run ref>`가 `packed-refs`를 다시 씀(D5 재현). ④ `gc.writeCommitGraph` 미설정 → `git gc`가 `objects/info/commit-graph`를 씀. ⑤ `GIT_GRAFT_FILE`·`core.commitGraph`·`rev-list --merges`·`merge-base --is-ancestor`·`worktree add --detach` 모두 2.43에서 동작 — **git ≥2.45가 필요한 기능은 없다**. ⑥ uv env 이름 `UV_PYTHON`·`UV_PYTHON_DOWNLOADS`·`UV_CACHE_DIR`·`UV_OFFLINE`·`--frozen`·`--offline` 확인(`UV_PYTHON_INSTALL_DIR`는 `[추정]`).

**조립형 워크플로 호환(§10 개정 대비)**: 추천은 phase 이름이 아니라 evidence 타입(`evidence.verify|test_first|review|ci`)·policy 키·관측 fact·`blocked` 사유·node invocation 개념(D17)으로만 쓴다. §10이 LangGraph식 node·edge·조건 라우팅·서브그래프로 바뀌어도 node가 이들을 `requires/produces`로 소비하면 된다. 단 하나의 원칙을 §9에 고정한다(리뷰 C9): **profile 필수 gate 집합은 run 수준 완료 계약**이며 그래프가 그 gate를 소비하는 node를 빼는 것으로 우회할 수 없다(§10 개정 시 validator 오류). RED/GREEN은 `test_first` modifier node, 리뷰는 `review` node, CI 상관은 6단계 `ci_watch` node의 산출물이다.

**AGENTS.md "하지 않을 것"과의 대조**: 사전 차단은 2규칙 그대로(G2·G19·G21의 추가 조건은 제어기 관측 분류와 제어기 자신의 env이지 셸 차단이 아님). lifecycle 면제 동사 4개 불변(G9는 이름 추가; D12는 AGENTS L21을 v1 사실 — 4동사, `abort`는 own-abort 특권 — 로 **정정**). 자기 신고는 어디서도 완료·gate 증거가 아님(spool `red_candidate`는 라우팅 힌트, behavior-preserving 자기 선언 기각, `actor.kind`는 감사 근거 아님). gate·hook 경로는 4등급 분류(G4). 새 `blocked` 사유(`gate_unavailable`·`leader_head_drift`·`leader_status_drift`·`repo_metadata_tampered`·`review_unavailable`)는 전부 복구 명령 통과.

---

## G2 — INV-3 vs 사용자 leader 변화 (#89·#165·#169·#170·#163·#100)

**추천(확정): INV-3′ 채택(D1 b′). r1에서 바뀐 것**: 보호 집합에서 `packed-refs`·`objects/info/**`를 빼고(제어기 자신의 정상 git 동작으로 깨짐, D5 실측) 제어기 env로 gc를 끈다; (c)는 reflog **연속 체인**(D4); (d) `run_commits`는 보안 경계가 아니라 **실수 경로 보조 탐지**(C1·D7); `status`는 기록하지 않고 `continue`만 fact·token을 만든다(C2); ack는 1단계 tripwire가 읽는 binding snapshot을 재캡처한다(D6); worker의 ack 거부는 best-effort(D8); `.agent-flow/` 소실은 G24.

### INV-3′ (3부)

**(1) 무쓰기 — 보호 집합을 열거한다(정본 §7.2에 단 한 곳).** v2 프로세스(제어기·worker·reviewer·hook·verify 임시 checkout)는 run 수명 동안 다음에 쓰지 않는다.
- leader working tree — 단 `.agent-flow/` 아래 **런타임 기록 경로**(`runs/`(claim·meta), spool, `skills-read.jsonl`, tripwire stamp cache; #100·#218·#167)는 제외. `.agent-flow/`의 **설치본**(`hooks/`·`bin/`·`runtime/`·`kit.json`·profiles)은 보호 집합에 **포함**(§15 install 차단이 고정, D9 지적).
- `<common>/HEAD`, `<common>/index`, `<common>/logs/HEAD`와 `logs/refs/**`(run ref의 `logs/` 제외), `config`, `hooks/`, `info/`(`info/exclude`는 worktree 생성 시 제어기가 쓰는 v1 경로라 **제외**).
- `<common>/refs/**` — 단 `refs/heads/af/<run>/**`·`refs/heads/int-<run>`과 그 `logs/`는 허용(§7.2).
- **관측 축으로 옮긴 것**(무쓰기 집합이 아님): `packed-refs`(제어기 `branch -D`가 다시 쓴다 — "run ref 외 항목 불변"으로 관측), `objects/info/**`(제어기 env `gc.auto=0 gc.autoDetach=false maintenance.auto=false core.commitGraph=false`로 제어기가 쓰지 않게 하고, 내용 변화는 G19 보안 digest 축).
- 어느 축에도 넣지 않는 것: `objects/`(`info/` 제외), `worktrees/`(G22에서 제어기 소유 checkout의 gitdir만 3단계 sandbox 거부 목록), `refs/remotes/**`, `FETCH_HEAD`.
- 예외: DONE 후 `leader_ff: on_done` 단일 ff(G14 증명 뒤).
- 강제 수단: sandbox 거부(3단계 worker; 1단계 reviewer·verify는 G6), 1단계 tripwire(worker = integration ws **bound**, G17), 제어기 관측(3). 1단계 worker에는 OS 강제가 없다 — **D15**.
- 정본 정정: §7.2 "worker worktree 전용 gitdir"는 **디렉터리** `<common>/worktrees/<name>/` 단위. §7.2 "leader snapshot에 `refs/`·`config` digest"는 철회하고 G19·G21의 보안 digest 집합으로 바꾼다.

**(2) 독립성.** Decision 입력은 ledger와 pin된 policy뿐이다(INV-1 그대로; C4). run이 참조하는 git 기준(`integration_base_oid`·`base_oid`)은 ledger fact(`run.created`·`ws.allocated`)에서 읽는다. 사용자가 leader를 움직여도 Decision 입력은 바뀌지 않는다. 실행 표면(hook·launcher·`af` 런타임·profile 설치본)은 §15 install 차단 + #100/#103 hook integrity + `bundle.pinned`(G8)가 고정하고, verify 환경은 대상 sha에서 만든다(G4). 비용 명시: 사용자의 `git clean -fdx`는 **G24**.

**(3) 귀속 판정 — `continue`가 관측 fact를 기록하고 `next()`는 fact만 읽는다. `status`는 기록하지 않는다(C2).**
- `status` = ledger projection + **비영속 관측 보고**(`observed_now`)를 **구분해** 출력. ledger·run-state·claim·checkout 쓰기 없음(G7). 기록된 보고(`recorded`)와 지금 관측이 다르면 "기록 후 변화 — `continue`로 재보고"를 표시한다.
- `continue` = 관측 → `leader.observed {observation_seq, head: {old,new,branch}, status_paths[], security_digest}` 기록 → `next()` → blocked면 그 레코드에 결속한 token을 `approval_command`로 발급(status 축만).
- **HEAD 축**: 허용 이동은 네 조건 모두 성립할 때만. (a) 같은 브랜치, (b) old가 new의 조상, (c) leader 자신의 `<common>/logs/HEAD`에 **old에서 new까지 leader가 기록한 연속 체인**이 있고 각 hop이 (a)(b)를 만족(두 관측 사이의 pull→commit→pull은 하나의 기록된 전진, D4; `core.logAllRefUpdates=false`인 leader는 모든 ff가 unrecorded가 되므로 `start`가 진단과 함께 거부), (d) `old..new`의 커밋 중 이 run의 ref tip(`refs/heads/af/<run>/**`·`int-<run>`)과 ledger에 기록된 run 커밋 sha(`evidence.tree`·`worker.turn_ended`)에서 도달 가능한 것이 없음. **(d)는 실수 경로(DONE 전 int를 main에 직접 merge·pull) 탐지이지 보안 경계가 아니다**(C1·D7): worker가 int tip을 되돌리거나 `cherry-pick`·`commit-tree`로 새 sha를 만들면 (a)–(d)를 통과한다. 적대적 경로는 3단계 sandbox(reflog·index·working tree 거부)가 닫고, 1단계는 D15의 명시 무강제 모드다. 위반 → `blocked(leader_head_drift, kind=branch|non_ff|unrecorded|run_commits)`, **approval_command 없음**(#169). `status`는 old/new OID와 발견한 run 커밋 목록을 출력해 사용자가 `git reset --hard <old>`(leader에서, 사용자 자신의 행위)로 되돌리거나 `abort`할 수 있게 한다.
- **status 축**(working tree·index): 변화 → `blocked(leader_status_drift)` + `approval_command`(G7). ack = `approval.leader_drift_ack {authorized_by, recorded_by, observation_seq, report_digest}`; token은 (run, observation_seq, 보고 digest)에 결속 → 보고된 상태만 재기준선, 이후 변화는 덮지 않음(#169). **ack 처리는 1단계 v1 형식 binding의 `leader_snapshot`을 보고된 상태로 재캡처한다**(tripwire가 bind 시점 snapshot을 비교하므로, 안 하면 run은 풀리고 worker는 exit 2에 갇힘 — `hooks/worktree-tripwire.py:68-84`, D6). attempt token이 env에 있는 프로세스와 task ws 호출의 ack 거부(`cli._foreign_checkout_target`, #372)는 **best-effort**다(`env -u`로 벗겨짐, 1단계 worker = host 세션은 `status`로 approval_command를 본다 — v1 `test_the_advertised_accept_flag_is_a_real_cli_option`과 같은 상태). 감사 근거는 `authorized_by`의 출처(§13)이지 이 거부가 아니다(D8).
- **보안 digest 축**: G19(`refs/replace/`·`objects/info/alternates`·`info/grafts`·`shallow`·`objects/info/commit-graph`) + G21(repo `config`와 그 `include`/`includeIf` 대상, `hooks/`, `info/attributes`) → 변화 시 `blocked(repo_metadata_tampered)`, 승인 불가, 복구 명령 통과.
- `.DS_Store` 단일 예외(#163), profile `tracked-only`는 ignored만 좁힘(#170) — status 축 규칙 그대로. `start`는 leader ignored 경로 수를 세어 `policy.leader_ignored_warn`(기본 1000) 초과면 `tracked-only` 선언을 권고하는 배너를 낸다(기본값 불변, D14 지적 ②).
- **attempt 비소비**: attempt 도중 관측된 leader drift는 `blocked(leader_*_drift)`로 가고 attempt·fix round를 소비하지 않는다. 1단계 tripwire exit 2는 collect가 **라우팅 힌트**로만 읽는다.
- **CI principal(`--no-approval`)**: 승인할 사람이 없으므로 status 축 drift도 `blocked(leader_status_drift)` → exit 2(fail-closed). CI 전제에 "`start` 뒤 checkout 무변경(캐시 복원·`setup-*`·lint 자동 수정은 `start` 전에)"을 추가한다(**D13**; "감사 fact만" 대안은 기각 — CI checkout이 leader이고 worker의 leader 쓰기가 바로 tripwire 대상).
- **잔여(명시)**: sandbox 없음 + 동적 경로 + leader에서 직접 commit/cherry-pick은 (a)–(d)를 통과한다. v1이 #165에서 수용한 구멍이며 (2)에 의해 Decision에는 무해하지만 leader 오염은 남는다. 3단계 sandbox가 닫는다.

**지키는 원장**: #89·#165 유지(귀속 판정 + (c) 체인 해석 + (d) 보조 탐지), #169·#170·#163·#100·#167·#218 유지, #86·#65 유지(bound 경계), #372 유지(ack 거부 분류, best-effort).
**guard**: `test_v2_processes_never_write_leader_protected_set`(N=16, §7.2 보호 집합 digest 전후 동일; `packed-refs`는 run ref 외 항목 비교), `test_controller_git_never_triggers_auto_gc_or_commit_graph`, `test_a_normal_leader_pull_does_not_stop_the_run`(attempt 중 ff), `test_two_leader_pulls_between_observations_are_one_recorded_advance`, `test_log_all_ref_updates_off_is_refused_at_start`, `test_head_axis_drift_is_never_acknowledgeable`, `test_leader_ff_that_contains_run_commits_is_head_drift_and_status_lists_them`, `test_leader_drift_during_attempt_does_not_consume_the_attempt`, `test_status_reports_observation_without_writing_and_continue_records_it`, `test_drift_ack_token_is_bound_to_the_recorded_observation`, `test_ack_recaptures_the_snapshot_the_stage1_tripwire_reads`, `test_run_decisions_do_not_depend_on_leader_head`, `test_tripwire_ignores_agent_runtime_writes`(#100 재작성), `test_ci_principal_status_drift_exits_2_without_approval`, `test_start_warns_above_ignored_threshold_without_changing_default`, `test_worker_cannot_write_leader_reflog_or_refs_under_sandbox`(3단계). 삭제: `test_leader_ff_during_worker_turn_is_attributed_to_worker`.
**기각한 대안**: INV-3 문자 유지(정상 pull 1회로 영구 blocked). 시간창 귀속. `run_commits`를 보안 속성으로 서술. CI에서 status 축을 감사 fact로만.

## G3 — RED·test-first 증거 원천 (#102·#255·#326·#378·#3)

**추천(확정): RED·GREEN 모두 제어기 관측 sha에 결속한 `evidence.test_first`. 결속 단위는 테스트 파일이 아니라 `test_closure`(C8). `execution: ci` 필수 gate는 1단계에서 로컬 실행(D4=(iii), D6). `test_paths` 스키마 신설(D11). node 계약 범위(D16)·재진입 경계(D17).**

`evidence.test_first {task, node_invocation, kind: new|repair, test_ids[], closure_digest, baseline: {sha: base_oid, result: absent|failed}, red: {sha, closure_blobs{path: blob_oid}} | null, green: {sha, verify_seq}}`
- **`test_closure`** = profile `test_paths[]` ∪ `test_config_paths[]`. 스키마 신설(1단계, #300 거부 규칙 적용; `_schema.yaml`에 test 경로 키가 없음을 확인 — D2 지적). `test_config_paths` 기본값: `conftest.py`(모든 깊이)·`pytest.ini`·`pyproject.toml`·`setup.cfg`·`tox.ini`. 배포 profile 전부에 `test_paths` 기본값을 선언한다(python: `tests/`; 그 외 언어는 profile별). 미선언 profile + `test_first`를 요구하는 composition → `start`가 키 이름을 담은 진단으로 거부.
- **baseline**: task `base_oid`에서 제어기 verify 1회(task당 캐시). `kind=new`는 receipt(JUnit/TAP)에 test_ids 부재, `kind=repair`는 test_ids가 **실패**로 기록됨(기존 실패 테스트 복구). baseline은 worker가 고르는 부모 커밋이 아니다.
- **RED(`kind=new`만)**: `sha_red ∈ base_oid..HEAD`(first-parent), `git diff base_oid..sha_red`가 **`test_closure` 안에만** 있음(diff로 검증). 제어기가 clean checkout(G22 위치, G21 env) verify: 정상 종료(signal·timeout·unavailable 아님, exit 126/127·ENOENT 제외), exit≠0, receipt에 각 test_id가 failed 또는 그 파일이 collection `error`, 실행 테스트 수 ≥1. `red.closure_blobs`에 closure 전체의 blob 기록.
- **GREEN**: `sha_green`(collect 시 task HEAD) receipt에 각 test_id passed ∧ **closure의 모든 blob**@sha_green == @sha_red(new) / @base_oid(repair) ∧ `sha_red..sha_green`(new) / `base_oid..sha_green`(repair)에 closure 밖 변경 ≥1. closure가 바뀌면 RED 무효 → 새 RED 커밋(closure 변경을 담은 test-only 커밋)이 필요하다. `conftest.py`의 hook으로 item을 비우는 우회(C8)는 closure 변경이라 RED 무효. 잔여 `[추정]`: 패키지 코드가 import 시 pytest 내부를 monkeypatch하는 경로 — 기계 차단 밖, `evidence.integrity` 규칙("비테스트 경로의 pytest/unittest import·`sys.modules` 조작" flag)과 review 각도로 다룬다. 결속 실패는 `policy.integrity: warn`을 타지 않는다 — `evidence.test_first` 부재로 node `produces` 미충족일 뿐.
- **sha 지명**: spool `red_candidate: <sha>`(untrusted, 라우팅 힌트). 없으면 `base_oid..HEAD`에서 closure-only 커밋을 오래된 순으로 `policy.max_red_probes`(기본 2)까지 probe.
- **sha 결속·재진입(D17)**: RED·GREEN receipt는 sha에 결속한 **불변 캐시**(§9 캐시 키)다. node가 그 receipt를 쓰는 것은 별도 fact `node.adopted {node_invocation, receipt_ref, sha}`로 기록한다. 재진입(backward route·self-loop·attempt+1·subgraph 재호출)은 새 `node_invocation`이며 **이전 invocation의 adoption은 무효**(#3 유지 범위) — 같은 sha의 receipt는 (sha == 현재 HEAD) ∧ (closure·plan_rev 무효화 조건에 안 걸림)일 때만 **재채택**할 수 있다. crash→attempt+1이 같은 sha의 RED를 무효화하지 않는다는 r1 문장은 "receipt는 남고 adoption을 다시 한다"로 읽는다.
- **node 계약 범위(D16)**: closure 불변은 `test_first` node의 계약이지 모든 작업의 규칙이 아니다. node가 없는 task의 완료 계약은 변동 없음(profile 필수 gate + `evidence.spec` + review 2+ + integrity). 기존 테스트 자체를 고쳐야 하는 작업에는 `test_first` node를 붙이지 않는다(plan validator: `test_first` 요구 task는 `kind` 선언 필수, `kind=new|repair` 밖이면 거부) — 그 작업은 `evidence.integrity(block|warn)`와 review가 덮는다.
- **`execution: ci` 필수 gate(D6, D4=(iii))**: v1 배포 `python.yaml`의 `test` gate가 `required: true` + `execution: ci`라서(`profiles/python.yaml:25-29`) r1 (i)은 Python 프로젝트(이 저장소 포함)의 `start`를 막고 (ii)는 첫 verify에서 같은 결과였다(D1 지적, critical). 1단계는 **유예 경로를 두지 않고** `execution: ci`인 필수 gate를 verify checkout에서 선언된 `command`로 로컬 실행한다. `ci_check` 상관·유예는 6단계 `ci_watch`가 `evidence.ci`를 만들 때. 로컬 실행 불가는 `gate_unavailable`(G5)로 **그 run에서** 드러난다(`start` 거부 없음). 선택 ci gate는 판정 무영향(#382). → **#255 유지**(유예가 없으므로 유예 조건은 공허 참, RED-first·로컬 gate 유지; r1의 "유지→변경" 철회). 6단계 유예 설계는 r1 문장 그대로(behavior-preserving은 `approval.change_kind(authorized_by=human|ci)` 또는 profile 고정 선언, `kind=repair` 무유예, 같은 sha 로컬 실패 무유예, CI fact는 GREEN sha에만).
- **그래프 vs profile(C9)**: profile 필수 gate 집합은 run 수준 완료 계약(§9). 그래프의 node `requires`만 보면 gate 소비 node를 빼서 우회되므로, §10 개정 시 validator가 "필수 gate를 소비하는 node 부재"를 오류로 본다.

**지키는 원장**: #102·#326·#378 유지(관측 실패 요구를 제어기 verify로), #3 유지(adoption 무효/receipt 캐시), #255 **유지**, #285 관찰 해소, #118 유지.
**guard**: `test_red_requires_controller_verify_at_closure_only_sha`, `test_closure_blob_change_invalidates_red`, `test_conftest_hook_at_green_invalidates_red`, `test_green_requires_change_outside_closure`, `test_repair_kind_uses_failing_baseline_at_base_oid`, `test_shell_not_found_exit_is_unavailable_not_red`, `test_reentered_node_needs_new_adoption_but_may_readopt_same_sha_receipt`, `test_backward_route_invalidates_adoptions_not_receipts`, `test_ci_only_required_gate_runs_locally_in_stage1_and_is_never_deferred`, `test_shipped_python_profile_starts_in_stage1`, `test_profile_without_test_paths_refuses_test_first_composition_at_start`, `test_test_first_node_is_not_required_for_test_editing_tasks`, `test_self_declared_behavior_preserving_never_skips_test_first`, `test_spool_red_candidate_is_routing_hint_not_evidence`.
**기각한 대안**: 같은 식별자 RED→GREEN만(r0). 테스트 파일 blob만 결속(r1). "부모 커밋 부재" baseline. CI 유예를 1단계에 둠. `start` 거부(r1 (i))·verify 흡수((ii)).

## G4 — gate 경로 pin vs 프로젝트 도구 (#286·#377·#333·#177·#368·#14·#131)

**추천(확정): 실행 파일을 4등급으로 분류한다(D7·D5). r1 3등급에 provider CLI를 더하고 host toolchain의 digest 차단을 철회한다.**

- **(i) kit 소유**(hook·판정기·vendored 도구·launcher): kit.json sha256 pin, 실행 전 검증(차단), `python -P`(#333), portable launcher(#177). PATH 탐색 금지.
- **(ii) host toolchain**(git·python·uv·node): 설치기가 install 시 해석한 **경로**를 kit.json에 pin(v1 Python pin 방식, #368). digest는 `toolchain.observed` fact·§9 캐시 키 입력이며 **차단 없음**(수 시간 run 중 `apt upgrade git`·`brew upgrade node` 1회로 abort 전용 차단에 빠지는 것은 v1에 없던 차단, D15 지적). 예외: launcher가 exec하는 Python만 v1대로 hook integrity(`test_replaced_launcher_interpreter_is_detected`).
- **(iii) 프로젝트 도구 — 환경은 verify checkout 안에서 대상 sha로부터 만든다.** `uv.lock`@sha 존재 → 그 checkout에서 `uv sync --frozen`(uv는 (ii) 경로; env는 G6/D10: `UV_PYTHON=<(ii) python>`, `UV_PYTHON_DOWNLOADS=never`, `UV_CACHE_DIR=<runtime root 아래 run 범위>`, `TMPDIR=<scratch>`; `policy.network: deny`면 `--offline`; 실패는 `gate_unavailable`). toolchain digest = sha256(`uv.lock`@sha) ⊕ uv digest ⊕ python digest. **lock 없는 필수 gate**: profile의 `provision`/`packages[]` 선언이 있을 때만 선언 PATH 명령을 **self-import 검사**(선언된 패키지 전부의 `__file__`이 checkout 아래; 패키지 없는 저장소는 선언이 비어 `start` 거부) 뒤 실행, 선언 없으면 `start`가 진단과 함께 거부(D16; "프로젝트 패키지"의 주체 미정의로 B11의 editable `.pth` 경로가 되살아나는 문제를 선언으로 닫음). **선택 gate**는 PATH fallback 허용(판정 무영향). 명시 argv(uv·Poetry·custom)는 변환하지 않되 같은 self-import 검사. 실행한 도구의 resolved 경로·digest는 `toolchain.observed`에 기록(C10의 shim 교체는 1단계 무강제 모드의 잔여 — D15 — 이며 기록은 사후 감사용). checkout `.venv` 계층은 clean detached checkout에 존재할 수 없으므로 공집합. 다른 lockfile(poetry.lock·package-lock)은 **D19**(잠정: 5단계 `provision` 선언).
- **(iv) provider CLI**(`claude`·`codex`·`omp`): install 시 resolved 경로 pin + 버전·digest를 `evidence.review.provenance`·`cost.call`에 기록, **차단 없음**(v1은 bare 이름 PATH 탐색 + 버전 관측 — `tests/test_reviewer_launch_policy.py:24-26`; 경로 pin은 강화, digest 차단은 자동 업데이트 1회로 run을 죽이므로 두지 않음).
- `policy.pinned`에는 digest·checkout 상대 경로만(#14·#131). 미분류 실행 파일(PATH 탐색·`npx @latest`)은 gate 경로 금지(`test_no_unpinned_executable_in_gate_path`가 네 등급을 열거). drift·RED 실행은 `continue` 관측에서, `next()` 밖(INV-1).
- AGENTS.md L23 문구(D5 확정): "gate·hook 경로의 실행 파일은 설계 §13의 네 등급(kit 소유: sha256 pin + 실행 전 검증 / host toolchain: install 시 경로 pin + digest 관측 / 프로젝트 도구: 대상 sha의 lockfile로 provisioning, lock 없는 필수 gate는 profile 선언 조건부 PATH + self-import / provider CLI: 경로 pin + 버전·digest 기록) 중 하나로 분류돼 있어야 한다. 미분류 PATH 탐색·`npx @latest`는 금지."

**지키는 원장**: #286·#377 **변경**(PATH 계층은 선언 조건부, `.venv` 계층 공집합 — C11 지적대로 "유지" 표기는 부정확), #333·#177·#368 유지, #14·#131 유지.
**guard**: `test_verify_environment_is_built_from_the_sha_not_the_leader`, `test_leader_uv_lock_does_not_select_checkout_environment`, `test_project_tool_runs_in_checkout_environment`, `test_no_lock_required_gate_needs_profile_declaration_and_self_import`, `test_optional_gate_may_fall_back_to_path`, `test_self_import_outside_checkout_is_unavailable`, `test_no_unpinned_executable_in_gate_path`(4등급 열거), `test_toolchain_or_provider_cli_change_is_observed_not_blocked`, `test_launcher_python_integrity_is_still_enforced`, `test_policy_pinned_has_no_absolute_paths`.
**기각한 대안**: start 1회 해석·절대 경로 pin(r0). host toolchain digest 차단(r1 (ii)). 3등급(provider CLI 미분류, r1).

## G5 — gate 실행 불가 (#378·#382·#119·#127)

**추천(확정, r1 그대로)**: `unavailable` = exec **이전** 실패(argv exec, 셸 없음: `ENOENT/EACCES/ENOEXEC`) 또는 G4 provisioning 실패(`uv sync`·self-import·(ii) 경로 부재)·exit 126/127. timeout은 계속 실패(`error`). 필수 gate unavailable → `blocked(gate_unavailable)`, attempt·fix round·review round 비소비, 복구 명령 통과. 선택 gate unavailable → 판정 무영향, 기록만. RED·GREEN은 unavailable에서 도출하지 않는다. `execution: ci` 필수 gate의 로컬 실행 불가도 여기로(D6).
**guard**: `test_unavailable_required_gate_blocks_without_consuming_attempt`, `test_unavailable_optional_gate_does_not_block`, `test_shell_not_found_exit_is_unavailable_not_red`, `test_verify_timeout_is_failure_not_unavailable`, `test_provisioning_failure_is_unavailable`.

## G6 — done의 2+ reviewer vs 1단계 범위 (#30·#25·#28·#33·#179·#406·#197·#314·#321·#232·#344)

**추천(확정): D2 = A′.** 1단계에 `multi_review` launcher 계약 + reviewer·verify용 Linux Landlock profile 2종. **자동 CI의 done 경로는 실제 Landlock 아래에서 fixture reviewer 실행 파일**(정상 verdict를 내는 subprocess)로 증명하고, 실제 provider 2+ done은 **수동 smoke job**(§16.1, 모델 호출·`AF_JOB_BUDGET_USD`)으로 — r1 "Linux CI에서 실제 2+ reviewer로 done"은 자동 CI가 모델을 부르지 않으므로(§16.1) 과장이었다(D10). §20 1단계 종료 조건에 "Linux: Landlock backend로 done 도달(fixture reviewer)"을 명기한다.
- launcher 계약: r1 그대로(2+ 독립 verdict, per-angle artifact·provenance·원문 argv 금지, Codex project instruction 비활성, `--safe-mode`/`--ephemeral`, timeout pgid 종료, stub 산출물 승인 불가, 잘못된 pool 전체 확장 금지).
- reviewer는 verify와 같은 **detached 임시 checkout(리뷰 대상 sha, G22 위치)**에서 돌고 `evidence.review.tree_hash = sha`.
- **Landlock은 allow-list다**(커널 헤더 `landlock.h:22` "deny-by-default … rules explicitly allow"; r1 "쓰기 거부 목록" 서술은 메커니즘이 반대, C5·D11). 허용한 디렉터리의 하위 경로는 거부할 수 없다. 두 profile: **reviewer** = `/` read + run scratch·provider state home write; **verify** = 위 + 임시 checkout + run 캐시(`UV_CACHE_DIR` 등) write. 성립 조건: **verify checkout에 kit 자산(`.agent-flow/`·machine config carry·local skill copy)을 복사하지 않는다**(#314 "`<checkout>/.agent-flow` 거부"는 그 경로가 없어서 성립); #321(symlink 이름·target)은 inode 기준이라 충족; #197(host 설정 디렉터리)은 HOME 전체 비허용 + provider state home을 run scratch로. 구현 방식: Python 표준 라이브러리에 바인딩이 없으므로 ctypes syscall 444–446 + `prctl(PR_SET_NO_NEW_PRIVS)`를 launcher `preexec_fn`에서, 최소 ABI 2 `[추정]`(REFER 포함) 를 capability probe로 확인. **구현 guard**(seatbelt 문자열 번역이 아님, C5): rename/unlink·symlink 이름/target·미존재 경로의 실제 subprocess 테스트(`test_isolation_fail_closed.py:518-660`의 의미). v1 #443은 merged이지만 기준 커밋 밖이고 코드 복사는 금지라 계약 테스트에서 새로 쓴다.
- uv·git env(D10·D12 지적): verify env에 `GIT_OPTIONAL_LOCKS=0`(프로젝트 테스트가 git을 부를 때 `index.lock`을 만들지 않게), G4(iii)의 uv env 4종. `policy.network` **1단계 기본 `inherit`**(`deny` + 빈 캐시면 `uv sync --offline`이 항상 실패).
- backend 없음 → launchable reviewer 빈 목록(#406 F1) → `blocked(review_unavailable)` + start 배너 경고. 판정 불능 재시도 1회 규칙(§9) 유지.

**지키는 원장**: 위 전부 유지. #406 F1 유지.
**guard**: `test_done_requires_two_independent_reviewer_approvals`(fixture reviewer, Landlock 아래), `test_reviewer_reads_detached_checkout_at_reviewed_sha`, `test_reviewer_sandbox_is_read_only_and_denies_host_config_dirs`, `test_verify_sandbox_writes_only_checkout_and_run_cache`, `test_verify_checkout_contains_no_kit_assets`, `test_landlock_denies_rename_unlink_and_symlink_escape`, `test_no_sandbox_backend_means_no_launchable_reviewer_and_review_unavailable`, `test_stub_reviewer_output_never_counts_as_approval`, `test_landlock_abi_probe_gates_backend_selection`.
**기각한 대안**: 1단계 done = verifying 정지. sandbox 전부 3단계. B(종료 조건 문구만 — A′가 B의 문구를 흡수).

## G7 — blocked 안내 명령 (#80·#73·#169·#290·#291·#218·#167)

**추천(확정)**:
- blocked·drift: `next_command = af status --worktree <int>`(읽기 전용). `approval_command`는 **status 축 drift에만** `af continue --worktree <int> --approve <token>`(token = `continue`가 기록한 `leader.observed` 레코드에 결속, G2(3)). HEAD 축·`run_commits`·`repo_metadata_tampered`·`hook_integrity`·`gate_unavailable`: approval_command 없음.
- pause(표시 artifact 승인 대기): `next_command = af continue --worktree <int>`, `approval_command = next_command + ' --approve <token>'`.
- §5 합성 규칙 정정: "`approval_command`는 항상 `continue --approve <token>`; `next_command`는 pause에서 `continue`, blocked·drift에서 `status`".
- `status` 쓰기 0의 범위: ledger·run-state·claim·checkout 바이트 쓰기 없음, 모델 호출 없음, checkout 생성·복원 없음(#218), **관측 fact 기록 없음**(C2 — 기록은 `continue`). runtime root 아래 성능 캐시(tripwire stamp cache #167) 쓰기는 허용하되 Decision 입력이 아니다.

**guard**: `test_drift_guidance_points_to_read_only_status`, `test_status_writes_no_ledger_claim_or_checkout_bytes`, `test_status_axis_drift_offers_approval_command_bound_to_recorded_report`, `test_head_axis_drift_has_no_approval_command`, `test_next_command_never_carries_the_approve_token`.

## G8 — profile 선택 (#236·#238·#81)

**추천(확정, r1 그대로)**: v1 선택 규칙을 `start`에서 1회 적용. `bundle.pinned.profile = {digest(원문 바이트), selected_by: env|explicit|auto, env_value|null, fallback_reason|null, config_root, groups[]}`. `status`/`continue`/`verify-done`은 pin만 읽는다. malformed → `start` rc≠0, run·claim·ws 잔류 없음(#81).
**guard**: `test_status_and_verify_done_use_the_profile_pinned_at_start`, `test_start_records_profile_selection_inputs`, `test_malformed_profile_fails_start_without_run_residue`, `test_env_profile_change_after_start_does_not_change_decision`.

## G9 — `af` alias (#368·#372·#151·#222)

**추천(확정, r1 그대로)**: `af` = 설치 launcher 파일 `<leader>/.agent-flow/bin/af`(MANAGED 목록·kit.json digest·interpreter pin). argv[0] bare 인식 집합 {`agent-flow`, `af`} **열거**, `_LIFECYCLE_COMMANDS`(4 동사) 불변. 이름 충돌 위험은 §6에 기록·수용.
**guard**: `test_af_and_agent_flow_launchers_are_judged_identically`, `test_lifecycle_exemption_stays_narrow`(이름 {agent-flow, af}·동사 4개), `test_replaced_af_launcher_content_is_detected`.

## G10 — Python 하한 (#329)

**추천(확정)**: 런타임 `requires-python >= 3.11`; CI matrix 3.11(`python-minimum` job, **required check**)·3.12·**3.13**(이 컨테이너 기본, D12). launcher·relay는 3.11 미만 후보를 건너뛰고 적격 후보 없으면 진단(#329). §16.1에 병기.
**guard**: `test_python_metadata_matches_runtime_minimum`, `test_launcher_skips_python_below_minimum_with_diagnostic`, `test_python_minimum_job_is_required`.

## G11 — 리뷰 diff 기준 (#208·#159·#142·#116)

**추천(확정, r1 그대로)**: task 리뷰 `base_oid..HEAD`, run 리뷰 `integration_base_oid..int HEAD`. 선형성(`rev-list --merges` 비어 있음, base가 조상) 위반 → `task.failed(history_not_linear)`. `integration_base_oid`: 새 int ws = profile 선언 base OID; `--reuse-existing-worktree` 채택 시에만 v1 #208 규칙을 `start`에서 1회 적용해 OID·`base_selected_by` pin. reviewer checkout은 G6·G22.
**guard**: `test_review_diff_base_is_pinned_base_oid`, `test_reuse_existing_worktree_pins_most_descendant_upstream_merge_base`, `test_worker_branch_with_merge_commits_is_not_integrated`.

## G15 — profile YAML 거부 (#300)

**추천(확정, r1 그대로)**: v1 거부 규칙을 1단계 guard로, `bundle.pinned.profile.digest`는 원문 바이트. 신설 키 `test_paths[]`·`test_config_paths[]`·`provision`·`packages[]`(G3·G4)도 같은 규칙 아래 스키마에 들어간다.
**guard**: `test_profile_family_yaml_with_duplicate_or_merge_keys_is_rejected_with_location`, `test_shipped_yaml_has_no_duplicate_keys`, `test_profile_pin_digest_is_over_raw_bytes`, `test_unknown_profile_keys_are_rejected_including_new_test_paths_typos`.

## G17 — integration ws 단계와 1단계 worker 배치 (#6·#126·#142·#153·#161·#323·#116)

**추천(확정, r1 그대로 + D15 연계)**: §20 표 정정. **1단계**: `start`가 integration ws 생성·v1 형식 claim; **worker = integration ws(bound, v1 claim)**, int 브랜치는 1단계에서 worker-writable; verify·리뷰는 int HEAD sha; 선형성은 `integration_base_oid..int HEAD`; tripwire는 bound라 유효. 1단계 worker는 OS 강제 없음 → `run.created.enforcement: none` fact + 배너(D15). **3단계**: task ws·`refs/heads/af/<run>/<task>/`·int 제어기 전용·병렬·v2 정리 계약·worker launcher·worker Landlock. guard 이름에 단계 접미사.
**guard(1단계)**: `test_stage1_worker_commits_land_on_int_branch_and_verify_uses_int_head`, `test_workspaces_land_in_central_root_not_leader_parent`, `test_listing_failure_never_degrades_to_empty_and_blocks_removal`, `test_manifest_publish_failure_preserves_ownership_and_base`, `test_machine_config_copy_never_overwrites_or_escapes`, `test_failed_start_leaves_no_claim_or_binding`, `test_run_created_records_enforcement_backend_or_none`. (3단계) `test_stage3_int_branch_is_written_only_by_controller`.

## G19 (신규, 리뷰 B3) — ref·working tree를 건드리지 않고 git의 답을 바꾸는 메타데이터

**공백**: `refs/replace/`, `objects/info/alternates`, `objects/info/commit-graph`, `info/grafts`, `shallow`. scratchpad 실측: `git replace` 뒤 `worktree add --detach <sha>`가 evil 트리를 꺼내고 `rev-parse HEAD`는 `<sha>` → `evidence.verify(tree_hash=<sha>)`가 다른 내용을 검증한 기록(INV-5 공동화). commit-graph는 generation number로 `--is-ancestor`에 답한다 `[추정]`. 원장 항목 없음(신규). 1단계(worker sandbox 없음)에서 열려 있다.
**추천(확정)**:
- 제어기의 **모든** git 호출 env에 `GIT_NO_REPLACE_OBJECTS=1`, `GIT_GRAFT_FILE=/dev/null`, `-c core.commitGraph=false`, `-c gc.auto=0 -c gc.autoDetach=false -c maintenance.auto=false`(G2(1) 관측 축 보강, D5). G21의 config 격리와 합쳐 §7.2 env 목록 한 곳에 둔다.
- `start`: `shallow` 존재 → 거부(§16 `fetch-depth: 0` 전제와 일치; reftable·worktreeConfig·`logAllRefUpdates=false` 거부와 같은 자리). `refs/replace/`·`objects/info/alternates`·`objects/info/commit-graph`·`info/grafts`의 현재 내용 digest를 `run.created.security_digest`에 pin.
- `continue` 관측이 같은 집합의 digest를 `leader.observed.security_digest`로 남기고 변화 시 `blocked(repo_metadata_tampered)`, 승인 불가, 복구 명령 통과. verify 전후 bracket은 G21.
- sandbox `objects/` 허용에서 `objects/info/` 제외(§7.2).
**guard**: `test_replace_ref_cannot_change_the_verified_tree`, `test_controller_git_ignores_commit_graph_replace_and_grafts`, `test_repo_metadata_change_blocks_but_recovery_passes`, `test_shallow_repo_is_refused_at_start`.

## G20 (신규, 리뷰 A12) — `status` 무쓰기 vs "모든 CLI 호출에 cost.call"

**검증**: §16.2의 `cost.call` 필드는 모델 usage → "모든 CLI 호출"은 **모델 CLI 호출**. 문구 모호성.
**추천(확정, C12·D17 반영)**:
- `cost.call`의 **생명주기**: 제어기가 모델 CLI를 spawn하기 **전**에 `cost.call(result=incomplete, call_id)`를 선기록(§9 `evidence.verify(incomplete)`와 같은 형태)하고 collect 때 usage로 확정한다. 제어기가 collect 전에 죽으면 복구(`continue`)가 그 `call_id`를 `usd=null, tokens=null, status=unobserved`로 **확정**한다 — 누락 호출이 분모에서 빠지지 않는다(#260).
- **host 세션 worker**(1단계, 제어기가 spawn하지 않음): v1 `claude_usage` wrapper가 있으면 그 기록을 `cost.call(kind=host)`로 옮기고, 없으면 `cost.call(kind=host, usd=null, status=unobserved)` 1건을 attempt마다 남긴다. 관측 주체는 collect를 수행하는 제어기.
- `status`/`next`/`fsck`/`metrics`/`cost`/`export`/`verify-done`은 모델 호출이 없고 ledger 쓰기도 없다(G7). 미가격·미관측 `null`, 0 아님.
- AGENTS.md L29 문구(D5 확정): "비용 ledger(설계 §16.2)는 제어기가 spawn한 모든 모델 CLI 호출에 `cost.call`로 붙는다(spawn 전 선기록, collect 시 확정). host 세션 worker의 usage는 wrapper가 있으면 기록하고 없으면 `kind=host, usd=null` 결측으로 남긴다. 미가격·미관측은 `null`, 0이 아니다."
**guard**: `test_status_makes_no_model_call_and_writes_no_ledger_record`, `test_every_spawned_model_cli_has_a_cost_call_record_or_null`, `test_cost_call_is_prerecorded_before_spawn_and_finalized_null_after_crash`, `test_host_session_attempt_leaves_a_cost_call_with_null_usage`.

## G21 (신규, 리뷰 D3) — git config가 지정하는 실행 파일과 제어기 git 호출의 격리

**공백**: G19는 object·ref 메타데이터만 닫는다. git config(전역·시스템·repo·`include.path` 대상)의 `filter.*.smudge|clean`, `merge.*.driver`, `diff.*.textconv`, `gpg.program`/`gpg.ssh.program`, `core.sshCommand`, `credential.helper`는 제어기 git 호출(verify checkout·3단계 `merge --no-ff`·commit)에서 **제어기 uid로 임의 명령을 실행**하고 checkout 내용을 blob과 다르게 만든다. scratchpad 실측(위 ①): 트리 안 `.gitattributes` + 전역 config filter로 `-c core.hooksPath=/dev/null`인 `worktree add --detach`의 파일이 바뀌고 `HEAD^{tree}`는 불변 → INV-5 공동화. 이 컨테이너의 전역 config가 실제로 `commit.gpgsign=true`·`gpg.ssh.program=/tmp/code-sign`이다. 1단계 worker(host 세션)는 HOME의 `.gitconfig`를 쓸 수 있다(v1 사전 차단 리터럴 밖, #197은 sandbox 아래에서만). 원장 항목 없음(신규). AGENTS L23("gate·hook 경로 미pin 실행 금지")을 제어기 git이 어기고 있었다.
**추천(확정, D8)**:
- 제어기의 모든 git 호출 env: `GIT_CONFIG_GLOBAL=<runtime root의 제어기 소유 config>`(install이 생성, kit.json digest), `GIT_CONFIG_NOSYSTEM=1`, `-c commit.gpgsign=false -c tag.gpgsign=false`, `-c user.name=<kit identity> -c user.email=<kit identity>`, 기존 `-c core.fsmonitor=false -c core.hooksPath=/dev/null`, G19 env. (§7.2 env 목록 통합.)
- repo `config`: `start`가 digest를 `run.created.security_digest`에 pin하고 `include`/`includeIf` 섹션이 있으면 그 대상 파일도 digest에 넣는다. repo `config`에 실행 파일을 지정하는 키(`filter.*`, `merge.*.driver`, `diff.*.textconv`·`.command`, `core.sshCommand`, `core.gitProxy`, `core.hooksPath`, `credential.helper`, `gpg.*program`, `alias.*`의 `!`) `[추정: 열거는 구현 시 git-config(1)로 확정]`가 있으면 `start`가 진단과 함께 거부하되 `policy.repo_config_executables: refuse|allow`(기본 `refuse`, pin 기록)로 사용자가 열 수 있다. `info/attributes`·`hooks/`도 digest 집합에.
- **verify 전후 digest bracket**: §9 조건 (3) "전후 tree hash 동일"과 같은 형태로 보안 digest(G19+G21 집합)를 verify 직전·직후에 찍어 다르면 `evidence.verify(result=invalid, reason=metadata_changed)` — 같은 `continue` 안에서 worker가 config를 바꾸는 race 차단. reviewer checkout도 같은 bracket.
**guard**: `test_tracked_gitattributes_filter_cannot_change_the_verified_checkout`, `test_controller_git_ignores_global_and_system_config`, `test_controller_never_signs_commits_or_calls_gpg_program`, `test_repo_config_include_targets_are_in_the_security_digest`, `test_repo_config_naming_executables_is_refused_at_start_unless_allowed`, `test_security_digest_is_bracketed_around_verify_and_review`.

## G22 (신규, 리뷰 D의 D9) — verify·reviewer 임시 checkout의 위치와 gitdir 보호

**공백**: §9는 `git worktree add --detach`만 말하고 위치가 없다. 1단계 worker(= `continue`를 실행하는 바로 그 host 세션)는 백그라운드 셸로 checkout 중인 트리·그 gitdir(`<common>/worktrees/<name>/HEAD`·`index`)을 건드릴 수 있고(§9 조건 (3)의 전후 hash 사이 창), r1은 `worktrees/`를 어느 축에도 넣지 않았다.
**추천(확정)**:
- 임시 checkout은 **runtime root 아래** `<runtime_root>/runs/<run_id>/checkouts/<seq>/`(= v1 사전 차단의 "runtime state" 리터럴 보호 + tripwire 제외 디렉터리 #218 규칙). leader 형제 경로·중앙 ws 루트가 아니다.
- 그 gitdir `<common>/worktrees/<name>/`는 제어기 소유. **3단계** worker sandbox는 worker 자기 ws의 gitdir 디렉터리만 허용하므로(§7.2) 자동으로 거부된다. **1단계**는 OS 강제 없음 → INV-5의 1단계 강도는 "v1 경계 강도(사전 차단 리터럴) + tree hash·보안 digest bracket(§9 (3)·G21)"이라고 정본에 명시한다(D15와 같은 잔여).
- 정리는 §7.5 계약(verify용 임시 ws 포함, 이미 기재).
**guard**: `test_temp_checkouts_live_under_runtime_root_and_are_tripwire_excluded`, `test_temp_checkout_path_is_a_protected_literal_for_the_stage1_boundary`, `test_verify_hash_bracket_detects_checkout_edit_during_verify`, (3단계) `test_worker_sandbox_denies_controller_owned_gitdirs`.

## G23 (신규, 리뷰 C15) — evidence 재사용과 node 재진입의 경계

**공백**: r1은 "같은 sha의 RED는 attempt+1에도 유효"라 했고 #3 대응(대응표 L159)은 재진입 freshness를 요구한다. 같은 sha로 node에 다시 들어왔을 때 과거 receipt를 바로 소비하면 새 라운드 요구를 생략하고, 매번 전부 재실행하면 crash 복구·캐시를 잃는다.
**추천(확정, D17; G3에 본문)**: **receipt 캐시**(불변, §9 캐시 키 `(sha, argv, toolchain digest, env allowlist digest, profile digest)`)와 **adoption fact**(`node.adopted {node_invocation, receipt_ref, sha}`)를 구분한다. 재진입(backward route·self-loop·attempt+1·subgraph 재호출)은 새 `node_invocation`이고 이전 adoption은 무효(#3). 재채택 조건: receipt의 sha == 현재 invocation의 HEAD ∧ closure·plan_rev·profile digest 무효화에 안 걸림. integration verify는 캐시 없음(§9 유지). §10 개정 시 node invocation id는 그래프 실행기의 기본 단위.
**guard**: `test_reentered_node_needs_new_adoption_but_may_readopt_same_sha_receipt`, `test_backward_route_invalidates_adoptions_not_receipts`, `test_receipt_from_a_different_sha_is_never_adopted`.

## G24 (신규, 리뷰 C3) — `.agent-flow/` 소실(`git clean -fdx`)과 durable state

**검증**: 제품의 ledger는 v1 경로 해석기의 **runtime root**(checkout 밖 git-private, #27·#19·§5)에 있으므로 `git clean -fdx`로 소실되지 않는다 — C3의 "재진입 정본·감사 자료 소실"은 제품에는 해당하지 않는다. 해당하는 것은 harness arm의 project 내 `.agent-flow/runs/` 매핑(§5)뿐인데 harness checkout은 일회용이고 사용자가 없다. 제품에서 지워지는 것은 `.agent-flow/`의 **설치본·claim·spool·stamp cache**다.
**추천(확정, D18)**: 설치본·claim 소실 → `blocked(hook_integrity)` 또는 `blocked(claim_missing)`, 복구 명령 통과. install은 활성 run 중 차단(§15·#216·#100 hash 세탁 금지)이고 **예외를 두지 않는다**. 출구: `abort`(ledger·int ws·run ref 보존) → 재설치 → 새 run을 `start --reuse-existing-worktree`로 int ws에서 시작(#116, 작업물 보존, run id는 새것, 이전 ledger는 archive). 정본 §5·§14.1에 행을 추가한다. harness arm은 §5 매핑 문구에 "일회용 checkout, 사용자 없음"을 명시.
**guard**: `test_product_ledger_survives_git_clean_in_leader`, `test_install_asset_loss_blocks_and_recovery_passes_without_install_exception`, `test_new_run_can_adopt_the_preserved_integration_ws_after_abort`.

---

## 결정 (D1–D5 확정, D6–D19 추가)

| # | 항목 | 확정 | 문안·근거 |
|---|---|---|---|
| D1 | INV-3 처분·AGENTS.md 문구 | **(b′) INV-3′** | AGENTS INV-3: "INV-3 v2 프로세스는 run 수명 동안 leader의 보호 집합(설계 §7.2에 열거; 예외는 run 전용 ref와 `.agent-flow/` 런타임 기록 경로)에 쓰지 않는다(DONE 후 단일 ff 제외). 사용자의 leader 변화는 세 축(HEAD·status·보안 digest)으로 분류하고 status 축만 승인 가능하다(#165·#169). Decision 입력은 INV-1 그대로다." — `run_commits`·"pin된 OID" 문구 제거(C4·D7·D9) |
| D2 | G6 1단계 범위 | **A′** | Landlock allow-list 2 profile 1단계 포함(실측 ABI 7), 자동 CI done = Landlock 아래 fixture reviewer, 실 provider = 수동 smoke(예산 `AF_JOB_BUDGET_USD`), verify checkout에 kit 자산 없음, 구현 guard(rename/unlink/symlink/미존재), 환경 정합(D12) |
| D3 | 강제 모드 status 축 | **(i) 1단계** | 모든 모드 v1 규칙. **3단계 착수 시 재결정**(강제 fact가 3단계에만 존재, D14). CI principal은 D13. ignored 임계 배너(기본값 불변) |
| D4 | G3 CI 유예 | **(iii)** | `execution: ci` 필수 gate를 1단계 verify에서 로컬 실행, 유예 경로·`start` 거부 없음, #255 **유지**(D6). (i)·(ii)는 배포 python profile을 막음(D1 지적) |
| D5 | AGENTS L23·L29 | **수정 문안** | L23 4등급(G4), L29 spawn 선기록·host 결측(G20). 본문 그대로가 아니라 위 문안 |
| D6 | `execution: ci` 필수 gate의 1단계 의미 | **로컬 실행** | = D4 (iii) |
| D7 | provider CLI 등급·host toolchain digest 차단 | **등급 (iv) 신설, (ii) digest 비차단** | 경로 pin + 관측·기록. launcher Python만 integrity |
| D8 | 제어기 git config 격리 | **채택** | G21: `GIT_CONFIG_GLOBAL`/`NOSYSTEM`, gpgsign off, identity, include 대상 digest, repo config 실행 키 거부(policy로 개방), verify·review 전후 digest bracket |
| D9 | 임시 checkout 위치·gitdir 보호 | **runtime root 아래** | G22. 1단계 INV-5 강도 = v1 경계 + bracket 명시 |
| D10 | `policy.network` 1단계 기본·uv env | **`inherit`**, env 4종 + `GIT_OPTIONAL_LOCKS=0` | G4(iii)·G6 |
| D11 | profile `test_paths[]`·`test_config_paths[]` | **신설(1단계)** | 기본값 배포 profile 전부, 미선언 + `test_first` 요구 → `start` 거부 |
| D12 | AGENTS L21·L34 정정 | **채택** | L21: 면제 4동사, `abort`는 own-abort 특권. L34: Python 3.11–3.13(런타임 하한 3.11), git ≥ 2.43(24.04 apt; 2.45 필요 기능 없음 — 실측), Landlock ABI ≥ 2 `[추정]`. §16.1 동일 |
| D13 | CI principal의 status 축 | **전제 조건(fail-closed)** | `start` 뒤 checkout 무변경; drift는 exit 2. "감사 fact만" 기각 |
| D14 | D3 표기 | **"3단계 착수 시 재결정"** | 1단계 결정이 영구 결정으로 읽히지 않게 |
| D15 | 1단계 무강제 worker를 제품 지원 모드로 인정하는가 | **사용자 확인 필요** — 잠정: **명시 무강제 모드** | 잠정 기본값: `run.created.enforcement: none|landlock|seatbelt` fact, `start` 배너·`status`에 "격리 미보장(v1 경계 강도)" 표시, 제품 GA 문서는 3단계 worker Landlock 뒤. `policy.require_write_enforcement` 기본값은 N>1 true(§7.2 그대로), N=1은 1단계 false. 대안(사용자 선택지): worker Landlock을 1단계로 당김(범위 증가, D2 A′ 위에 worker profile 1종 추가) |
| D16 | test closure 불변의 적용 범위 | **`test_first` node 계약** | node 없는 task 완료 계약 불변; 테스트 수정 작업은 node 미부착, integrity+review |
| D17 | evidence 재사용·node 재진입 | **receipt 캐시 / adoption fact 분리** | G23 |
| D18 | `.agent-flow/` 소실·durable state | **runtime root 유지, install 예외 없음, abort→재설치→int ws 채택** | G24 |
| D19 | lock 없는·Poetry·Node 프로젝트의 1단계 지원 범위 | **사용자 확인 필요** — 잠정: 1단계 = uv.lock + 선언 PATH(필수)·PATH(선택), 그 외 lockfile은 5단계 `provision` 선언 | #286·#377 변경 표기. 대안: poetry.lock·package-lock provisioning을 1단계에(범위 증가) |

## 채택 시 대응표 수정(적용됨)

#255 유지(비고: 1단계 로컬 실행, 유예 6단계), #286·#377 **변경**(PATH 계층 선언 조건부, `.venv` 공집합, lock@sha provisioning), #208 비고(adopt 시 1회 선택 후 pin), #89·#165 비고(INV-3′·체인·`run_commits` 보조 탐지), #169 비고(ack token 결속·snapshot 재캡처·best-effort), #170 비고(D3·배너), #382 비고(unavailable 분류 확장), #406·#30 비고(A′), #80 비고(G7), #102·#326 비고(G3; #326은 G16 잔존), #236·#300·#329·#368·#372 비고, #3·#260·#27·#116·#197·#314·#321 비고 보강, #87·#88·#195·#222 ⚠ 해소(G1: AGENTS L21 정정으로 완결). ⚠ 잔존 5건: #86(G12 잠정, D15)·#225·#243(G14·G18)·#326(G16)·#362(G13). §18.2에 G19–G24 행.

---

## 리뷰 지적 처분표 (r1: A·B)

| 리뷰 | # | sev | G | 처분 | 근거 한 줄 |
|---|---|---|---|---|---|
| A | 1 | high | G2 | 수용 | `test_a_normal_leader_pull_does_not_stop_the_worker`는 bound 중 ff → worker 쓰기 허용 단정. 시간창 규칙 삭제 |
| A | 2 | high | G2 | 부분 수용 | tripwire는 binding 없으면 exit 0(hook L60-66) 맞음. 단 1단계 worker는 int ws **bound**(§20 L506)라 유효; unbound는 3단계 G12 — 1단계 선행 조건으로 올리지 않음 |
| A | 3 | high | G2 | 부분 수용 | 3조건을 "허용 이동 형태"로 재명명, sandbox가 reflog 거부. "첫 이벤트 이전 실행" guard는 시간창 삭제로 무의미 |
| A | 4 | high | G2 | 부분 수용 | INV-3′(2) 문구 축소. 설치본·profile·venv는 §15·#100/#103·bundle pin·G4가 이미 고정 — 새 guard 없이 인용 |
| A | 5 | medium | G2 | 수용 | §7.2 L229 허용 집합과 L230 `refs/` digest 충돌 확인. 보호/허용 집합 열거 |
| A | 6 | high | G3 | 수용 | §9 L288·L315 integrity `warn`, v1 guard L394는 entry baseline 결속. test blob 결속·test-only diff·warn 비경유 |
| A | 7 | medium | G3 | 수용 | v1 `test_observed_failing_test_command_passes`(L150)는 기존 실패 테스트를 RED로 인정. `kind=repair` 추가 |
| A | 8 | high | G3 | 수용 | v1 guard L349·L369 제외 조건 확인. 1단계 미지원 + 6단계 CI fact 결속 |
| A | 9 | high | G4 | 수용 | v1 guard L23·L51은 `uv run --locked`·project venv 실행. launcher digest ≠ toolchain pin |
| A | 10 | high | G4 | 수용 | v1 guard L105-130 "leader uv.lock must not select". 환경은 sha에서, 관측은 `continue` |
| A | 11 | high | G6 | 부분 수용 → D2 | §7.2 L228·§20 L508·`test_review_availability_reports_missing_sandbox_off_macos` 확인. 추천 A, B는 종료 조건 문구 정정 조건부 |
| A | 12 | medium | G7 | 부분 수용 → G20 | §16.2 L410 필드는 모델 usage. 실제 충돌 아닌 문구 모호성, 명확화 |
| A | 13 | medium | G11 | 부분 수용 | #208 guard L317·L350 확인. adopt(`--reuse-existing-worktree`) 시 1회 선택 후 pin; 새 int ws는 구성상 해당 없음 |
| B | 1 | critical | G2 | 수용 | 위 A1과 동일 fixture. 4번째 필요조건 `run_commits` 채택, 잔여 명시 |
| B | 2 | high | G2 | 수용 | `test_tripwire_detects_a_head_move_the_leader_never_recorded`(L1523)는 `logs/HEAD` 조작. 보호 집합에 `logs/**` 포함, gitdir 디렉터리 단위 |
| B | 3 | high | G2 신규 | 수용 → G19 | §9 L284 detach checkout·§7.2 L230 env에 replace/commit-graph 무력화 없음. 원장 항목 없음 |
| B | 4 | medium | G2 | 수용 | `test_tripwire_ignores_agent_runtime_writes`(L1563)·#100 L106. `.agent-flow/` 제외·`git clean` 비용 명시 |
| B | 5 | medium | G2 | 수용 | hook L71-84 exit 2 fact 없음, §4.2 L156. drift → blocked, attempt 비소비, 신호는 힌트 |
| B | 6 | medium | G2 | 수용 | `test_the_advertised_accept_flag_is_a_real_cli_option`(L855) worker 호출 가능. §13 L363 `authorized_by` 적용, worker·task ws 거부 |
| B | 7 | medium | G2 | 보류 → D3 | §0.1 R4·§7.1 `--allow-dirty` 확인. 원장 #169·#170 변경이라 사용자 결정; 1단계 v1 유지, 비용 명시 |
| B | 8 | high | G3 | 수용 | §4.1 L131 done에 CI 없음·§7.4 L245 push는 DONE 뒤, v1 L308-315 behavior-preserving은 artifact 선언. 1단계 미지원 |
| B | 9 | high | G3 | 수용 | 위 A6. blob 결속·non-test 변경·`base_oid` baseline·126/127 제외·sha 결속 |
| B | 10 | medium | G3 | 수용 | §8.1 L261 collect는 HEAD만. `red_candidate` 힌트 + `max_red_probes` |
| B | 11 | critical | G4 | 수용 | 위 A9·A10 + #14·#131 절대 경로 금지. G4 재작성 |
| B | 12 | medium | G4·G5 | 수용 | §9 L284 캐시 키에 toolchain 이미 있음; `test_a_missing_gate_executable_is_recorded_as_unavailable` exit None; #285. drift 차단 철회, 126/127 unavailable |
| B | 13 | medium | G4 | 수용 | #177 L119·#368 L375 Python pin 방식. host toolchain 등급 (ii) |
| B | 14 | high | G6 | 부분 수용 → D2 | §4.1·§20·#406 F1 확인. r0 기각 사유 정정, A 추천·B 대안 병기 |
| B | 15 | medium | G6·G11 | 수용 | `test_multi_review_sweeps_the_scope_the_profile_declared`는 bound checkout 리뷰; §7.2 L229는 자기 ws 안 merge 불차단. detached 리뷰·선형성 |
| B | 16 | medium | G7 | 수용 | §5 L182 합성 규칙 + `test_acknowledged_leader_drift_rebaselines_the_reported_state`(L662-695) 해제 수단 요구. 규칙 정정 |
| B | 17 | low | G8 | 수용 | #236 L217 구분 항목 기록 |
| B | 18 | low | G9 | 수용 | #372 L396 root 검증은 launcher 경로 쪽. launcher 파일 + 이름 집합 열거, 충돌 위험 기록 |
| B | 19 | low | G10 | 수용 | #329 L318 "required pytest check는 python-minimum job도 성공" |
| B | 20 | low | G15 | 수용 | #300 L252 중복 키 거부는 파싱 전 바이트 규칙 |
| B | 21 | medium | G17 | 수용 | §20 L506 1단계 worker = int ws v1 claim, §7.2 L229 3단계 int 제어기 전용. 단계별 배치·guard 접미사 |

## 리뷰 지적 처분표 (r2: C·D)

C = `dec_review_codex.md`(GPT-6.1-sol), D = `dec_review_fable.md`(Fable 5.1). 검증 열의 "실측"은 이 컨테이너·scratchpad에서 직접 확인한 것.

| 리뷰 | # | sev | 대상 | 처분 | 검증·근거 한 줄 |
|---|---|---|---|---|---|
| C | 1 | high | D1 (d) | 수용 | int tip 되돌림·`cherry-pick`으로 (a)–(d) 통과 — 논리 성립. `run_commits`를 보조 탐지로 격하, ledger 기록 sha도 대조, 보안 속성 문구 제거. "N=1 worker OS 경계를 1단계에"는 D15로(잠정 명시 무강제) |
| C | 2 | high | D1 status/continue | 수용 | r1 L29 vs L97 충돌 확인. `status`는 비영속 보고, `continue`가 `leader.observed` 기록·token 발급(G2(3)·G7) |
| C | 3 | high | D1 `git clean` | 부분 수용 → G24 | 제품 ledger는 runtime root(#27 L84 "checkout 밖 git-private", §5 L173) → 소실 없음; harness 매핑만 project 내(일회용). 설치본·claim 소실의 복구 절차는 수용(D18) |
| C | 4 | medium | D1 AGENTS 문안 | 수용 | AGENTS L11 INV-1은 "ledger와 policy". 문안을 §7.2 참조 + "INV-1 그대로"로 |
| C | 5 | high | D2 Landlock | 수용 | `landlock.h:22` deny-by-default + allow 규칙 실측. allow-list 서술·구현 guard 조건 명시(G6) |
| C | 6 | medium | D2 환경 | 수용(B 체크포인트는 기각) | git 2.43·Python 3.13 실측(D12). Landlock ABI 7·`unshare` 실측으로 A′ 실현 가능성 확인 → B 불채택, 환경·probe·smoke 조건 명시 |
| C | 7 | low | D3 (ii) | 수용 | (ii) 근거 문구 "탐지 기여 0" 삭제. 3단계 격리 계약 전체 검증 뒤 재결정(D14) |
| C | 8 | high | D4 G3 결속 | 수용 | conftest hook 우회 — 논리 성립. `test_closure`(테스트+conftest+runner 설정) 결속, 변경 시 RED 무효(D11) |
| C | 9 | medium | D4 범위 | 부분 수용 | (iii) 채택으로 `start` 거부 자체가 사라짐. "profile 필수 gate = run 수준 완료 계약, 그래프가 생략 불가"를 §9 원칙으로 |
| C | 10 | high | D5 PATH fallback | 수용 | self-import는 도구 무결성이 아님 — 성립. 필수 gate PATH는 profile 선언 조건부 + resolved digest 기록; 정책 변경으로 표기(#286 변경) |
| C | 11 | medium | D5 범위·#286 | 수용 → D19 | `test_python_gate_environment.py:23,119` 확인. #286·#377 변경 표기, 다른 lockfile은 사용자 확인(잠정 5단계) |
| C | 12 | high | D5 G20 | 수용 | r1 L141 host 세션 worker 확인. 선기록·collect 확정·crash 시 null 확정·host 결측 표기 |
| C | 13 | high | D1·D2 무강제 worker | 수용 → D15 | r1 L35 잔여 vs L168 단정 충돌 확인. 사용자 확인 필요, 잠정 명시 무강제 모드 |
| C | 14 | medium | D4 blob 불변 범위 | 수용 → D16 | `test_first` node 계약으로 한정, 테스트 수정 작업은 node 미부착 |
| C | 15 | medium | D1·D4 재진입 | 수용 → D17·G23 | `test_backward_route_invalidates_intermediate_fresh_artifacts`(L3399)·`test_self_loop_route_refreshes_phase_entered_at`(L4846) 확인. receipt/adoption 분리 |
| D | 1 | critical | D4 (i)/(ii) | 수용 → (iii) | `profiles/python.yaml:25-29` `required: true`+`execution: ci` 실측(배포 13개 중 유일). `test_ci_deferral_respects_omitted_required_default_but_not_optional_gate`(L334) 확인. #255 유지로 복귀 |
| D | 2 | medium | D4 `test_paths` | 수용 → D11 | `_schema.yaml`에 test 경로 키 없음 실측(grep 0건). 스키마 신설·기본값·미선언 거부 |
| D | 3 | high | D1 git config 실행 파일 | 수용 → G21·D8 | 실측 ①(smudge로 checkout≠blob, tree 불변) + 이 컨테이너 전역 config `gpg.ssh.program=/tmp/code-sign` 확인 |
| D | 4 | medium | D1 (c) 마지막 항목 | 수용 | `test_head_moved_without_the_leader_recording_it_is_blocked`(L2135)는 1회 ff 뒤 마지막 줄 삭제만 — 다중 hop 단정 없음. 체인 정의 + `logAllRefUpdates=false` 거부. "v1 구현이 체인을 받아들인다"는 소스 미포함이라 근거로 쓰지 않음(#89 원문이 근거) |
| D | 5 | medium | D1 무쓰기 집합 | 수용 | 실측 ③④(`branch -D`가 `packed-refs` 재작성, gc가 `objects/info/` 씀). 제어기 env gc 끔, `packed-refs`·`objects/info/**` 관측 축 |
| D | 6 | medium | D1·D3 ack vs tripwire | 수용 | `hooks/worktree-tripwire.py:68-84` bind 시점 snapshot 비교, `test_host_write_boundary.py:274,305` snapshot 보존 확인. ack 시 재캡처 |
| D | 7 | medium | D1 (d) | 수용 | = C1. 설명 축소, `status`에 OID·run 커밋 목록, AGENTS 문안에서 제거 |
| D | 8 | low | D1 ack 거부 | 수용 | `test_the_advertised_accept_flag_is_a_real_cli_option`(L855) 확인. best-effort 표기 |
| D | 9 | low | D1 AGENTS 문안 5건 | 수용 → D1·D12 | `_LIFECYCLE_COMMANDS == {continue, run, start, status}`(L2295) 실측, AGENTS L21 6개 → 4개 + abort 특권. 예외·policy·`.agent-flow/` 하위·3축·L34 전부 반영 |
| D | 10 | high | D2 "실제 2+ reviewer" | 수용 → A′ | §16.1 L407 수동 트리거, §20 L506 종료 조건 확인. 자동 CI = fixture reviewer under Landlock |
| D | 11 | medium | D2 allow-list | 수용 | = C5. verify checkout에 kit 자산 없음이 #314 성립 조건, guard 추가 |
| D | 12 | medium | D2·D5 uv env | 수용 → D10 | uv env 이름 실측 ⑥(`UV_PYTHON_INSTALL_DIR`는 `[추정]`). network 기본 `inherit`, `GIT_OPTIONAL_LOCKS=0` verify env |
| D | 13 | medium | D3 | 수용(① 표기, ② 전제 조건) → D13·D14 | §7.2 L228·§16.1 L404 확인. "감사 fact만" 대안은 기각 — CI checkout이 leader이므로 fail-closed 유지 |
| D | 14 | low | D3 비용 | 수용 | `_schema.yaml:56-68` 실측 주석 확인. `start` ignored 임계 배너, 기본값 불변 |
| D | 15 | high | D5 provider CLI | 수용 → D7 | `test_reviewer_launch_policy.py:24-26` bare 이름, `test_hook_integrity.py:550-597` Python만 pin 확인. 4등급, (ii) digest 비차단 |
| D | 16 | medium | D5 L23 둘째 문장 | 수용 → D16(G4) | 선언 조건부 PATH + self-import 주체 = 선언 패키지. #286 변경 |
| D | 17 | low | D5 L29 | 수용 | = C12. host 세션 결측 표기 |
| D | D6–D14 | — | 빠진 결정 | 전부 확정(D6–D14) | 위 결정표 |
