# 1단계 차단 설계 공백 처분 추천안 (§18.2 G2–G11·G15·G17 + 신규 G19·G20)

상태: **r1 (r0 + 리뷰 A·B 반영)**. 채택되면 정본 §4.3·§5·§6·§7.1·§7.2·§9·§13·§16.1·§16.2·§18.2·§20과 AGENTS.md(INV-3·L23·L29)를 고치고 이 문서는 근거 기록으로 남긴다. 이 문서 자체는 정본·AGENTS.md를 바꾸지 않는다.
입력: r0, 적대적 리뷰 A(GPT-6.1-sol, 13건)·B(Fable 5.1, 21건), 설계 v2.2, 대응표 `docs/regression-ledger/v2-mapping.md`, 원장·guard 원문 `references/v1@b421c977/`(읽기 전용), `AGENTS.md`. 리뷰 지적은 전부 원문(원장 줄·guard 소스·설계 줄)으로 다시 확인했고 처분표는 끝에 있다. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

**조립형 워크플로 호환(§10 개정 대비)**: 아래 추천은 phase 이름이 아니라 evidence 타입(`evidence.verify|test_first|review|ci`)·policy 키·관측 fact·`blocked` 사유로만 쓴다. §10이 LangGraph식 node·edge·조건 라우팅·서브그래프로 바뀌어도 node가 이들을 `requires/produces`로 소비하면 되고, 어떤 추천도 고정 phase 순서를 전제하지 않는다. RED/GREEN은 `test_first` modifier node, 리뷰는 `review` node, CI 유예는 6단계 `ci_watch` node의 산출물이다.

**AGENTS.md "하지 않을 것"과의 대조**: 사전 차단은 2규칙 그대로(G2의 추가 조건은 관측 분류이지 셸 차단이 아님). lifecycle 면제 동사 4개 불변(G9는 이름 추가, 동사 추가 아님). 자기 신고는 어디서도 완료·gate 증거가 아님(spool `red_candidate`는 라우팅 힌트, behavior-preserving 자기 선언 기각). gate·hook 경로는 3등급 pin(G4). 새 `blocked` 사유(`gate_unavailable`·`leader_*_drift`·`repo_metadata_tampered`·`ci_gate_unsupported`)는 전부 복구 명령 통과.

---

## G2 — INV-3 vs 사용자 leader 변화 (#89·#165·#169·#170·#163·#100)

**추천: INV-3′ 채택. r0의 "worker 턴 중 관측 변화는 worker 귀속" 규칙은 삭제한다**(리뷰 A1·B1 — 원문 guard `test_a_normal_leader_pull_does_not_stop_the_worker`는 세션이 **bound된 채** leader를 ff하고 worker 쓰기가 계속 허용됨을 단정한다. r0 규칙은 그 fixture에서 drift를 낸다. 시간창 귀속은 관측자도 없고(tripwire는 fact 없이 exit 2, spool은 untrusted) 행위자 증거도 아니다).

### INV-3′ (3부)

**(1) 무쓰기 — 보호 집합을 열거한다.** v2 프로세스(제어기·worker·reviewer·hook·verify 임시 checkout)는 run 수명 동안 다음에 쓰지 않는다.
- leader working tree — 단 `.agent-flow/` 런타임 경로(`runs/`, spool, `skills-read.jsonl`, tripwire stamp cache, #100·#218·#167)는 제외.
- `<common>/HEAD`, `<common>/index`, `<common>/logs/**`, `packed-refs`, `config`, `hooks/`, `info/`, `objects/info/**`.
- `<common>/refs/**` — 단 `refs/heads/af/<run>/**`·`refs/heads/int-<run>`과 그 `logs/`는 허용(§7.2 L229).
- 어느 축에도 넣지 않는 것: `objects/`(`info/` 제외), `worktrees/`, `refs/remotes/**`, `FETCH_HEAD`(사용자 fetch·worker 커밋·ws 생성이 정상적으로 바꾼다).
- 예외: DONE 후 `leader_ff: on_done` 단일 ff(G14 증명 뒤).
- 강제 수단: sandbox 거부(3단계 worker; 1단계 reviewer·verify는 G6), 1단계 tripwire(worker = integration ws **bound**, G17), 제어기 관측(3).
- 정본 정정: §7.2 L229 "worker worktree 전용 gitdir(`index`,`HEAD`,`logs/HEAD`…)"는 **디렉터리** `<common>/worktrees/<name>/` 단위다(파일 이름 매칭이면 leader의 `<common>/logs/HEAD`가 열린다, B2). §7.2 L230 "leader snapshot에 `refs/`·`config` digest"는 철회하고 아래 보안 digest 집합으로 바꾼다(`refs/` 전체 digest는 worker 커밋·사용자 fetch마다 바뀌어 #89 false block, A5·B2).

**(2) 독립성 — 과장 없이 쓴다.** Decision 입력은 ledger와 policy뿐이고(INV-1), run이 참조하는 git 기준은 모두 `run.created`·`ws.allocated`에 pin한 OID(`integration_base_oid`·`base_oid`)다. 사용자가 leader를 움직여도 Decision 입력은 바뀌지 않는다. **실행 표면**(hook·launcher·`af` 런타임·profile 설치본)은 leader 안 `.agent-flow/`에 있으며 §15 install 차단 + #100/#103 hook integrity + `bundle.pinned`(profile digest, G8)가 고정한다. verify 환경은 leader가 아니라 대상 sha에서 만든다(G4). 비용 명시: 사용자의 `git clean -fdx`가 `.agent-flow/`를 지우면 hook integrity 위반 → `blocked(hook_integrity)`(복구 명령 통과) — run 정확성은 안 깨지지만 진행은 멈춘다(B4·A4).

**(3) 귀속 판정 — `continue`/`status` 관측이 fact를 남기고 `next()`는 fact만 읽는다.**
- **HEAD 축**: 허용되는 이동은 네 조건 모두 성립할 때만. (a) 같은 브랜치, (b) old가 new의 조상, (c) leader 자신의 reflog(`<common>/logs/HEAD` 마지막 항목)가 이 이동, (d) **`old..new`의 커밋 중 이 run의 ref tip(`refs/heads/af/<run>/**`·`refs/heads/int-<run>`)에서 도달 가능한 것이 없음**. (a)–(c)는 "허용할 이동 형태"이지 사용자 인증이 아니다(A3). (d)는 worker 코드가 사용자 ff로 위장해 leader에 들어가는 경로를 기계적으로 닫는다(B1) — #165 "세 조건이 모두 성립할 때만"에 필요조건을 더하는 것은 면제 축소이지 확대가 아니며, v1 guard(사용자 커밋 ff)는 run ref가 없으므로 그대로 통과한다. 위반 → `blocked(leader_head_drift, kind=branch|non_ff|unrecorded|run_commits)`, **approval_command 없음**(#169). 출구는 사용자가 leader를 되돌리거나 `abort`. 비용 명시: 사용자가 DONE 전에 int 브랜치를 main에 직접 merge하고 pull하면 `run_commits`로 막힌다(의도된 것, 출구는 abort).
- **status 축**(working tree·index): 변화 → `blocked(leader_status_drift)` + `approval_command`(G7). ack = `approval.leader_drift_ack {authorized_by, recorded_by, observation_seq, report_digest}`; token은 (run, observation_seq, 보고 digest)에 결속 → 보고된 상태만 재기준선, 이후 변화는 덮지 않음(#169). attempt token이 env에 있는 프로세스(worker)와 task ws에서의 호출은 거부(`cli._foreign_checkout_target`, #372; §13 에이전트 독자 승인 거부)(B6).
- **보안 digest 축**: `config`·`hooks/`·`info/`·`objects/info/alternates`·`refs/replace/`·`shallow`·`info/grafts` → 변화 시 `blocked(repo_metadata_tampered)`, 승인 불가(G19).
- `.DS_Store` 단일 예외(#163), profile `tracked-only`는 ignored만 좁힘(#170) — status 축 규칙 그대로.
- **attempt 비소비**: attempt 도중 관측된 leader drift는 `blocked(leader_*_drift)`로 가고 attempt·fix round를 소비하지 않는다(G5와 같은 규칙). 1단계 tripwire exit 2는 collect가 **라우팅 힌트**로만 읽고 fact는 제어기 관측이 만든다(B5).
- **잔여(명시)**: sandbox 없음 + 동적 경로 + leader에서 직접 commit/cherry-pick은 (a)–(d)를 통과한다. v1이 #165에서 수용한 구멍이며 (2)에 의해 Decision에는 무해하지만 leader 오염은 남는다. 3단계 sandbox가 닫는다. "안전 쪽 오탐"으로 덮지 않는다(B1).

**지키는 원장**: #89·#165 유지(귀속 판정 + 필요조건 추가), #169·#170·#163·#100·#167·#218 유지, #86·#65 유지(bound 경계), #372 유지(ack 거부 분류).
**guard**: `test_v2_processes_never_write_leader_protected_set`(N=16, 보호 집합 digest 전후 동일, `.agent-flow/`·objects·worktrees·remotes는 fixture에서 제외), `test_a_normal_leader_pull_does_not_stop_the_run`(attempt 중 ff), `test_head_axis_drift_is_never_acknowledgeable`, `test_leader_ff_that_contains_run_commits_is_head_drift`, `test_leader_drift_during_attempt_does_not_consume_the_attempt`, `test_leader_drift_ack_is_refused_from_worker_or_task_ws`, `test_run_decisions_do_not_depend_on_leader_head`, `test_tripwire_ignores_agent_runtime_writes`(#100 재작성), `test_worker_cannot_write_leader_reflog_or_refs_under_sandbox`(3단계). 삭제: `test_leader_ff_during_worker_turn_is_attributed_to_worker`.
**기각한 대안**: (a) INV-3 문자 유지 — 정상 pull 1회로 영구 blocked, 해제 명령을 만들면 #165가 철회한 면제 확대 경로. 시간창 귀속 — 위. 강제 모드에서 status 축 비차단(B7)은 결정 D3로 보류.

## G3 — RED·test-first 증거 원천 (#102·#255·#326·#378·#3)

**추천: RED·GREEN 모두 제어기 관측 sha에 결속한 `evidence.test_first`로 정의한다. CI 유예는 1단계 미지원.**

`evidence.test_first {task, attempt(provenance만), kind: new|repair, test_ids[], baseline: {sha: base_oid, result: absent|failed}, red: {sha, test_blobs{path: blob_oid}} | null, green: {sha, verify_seq}}`
- **baseline**: task `base_oid`에서 제어기 verify 1회(task당 캐시). `kind=new`는 그 receipt(JUnit/TAP)에 test_ids 부재, `kind=repair`는 test_ids가 **실패**로 기록됨(기존 실패 테스트 복구 — v1 `test_observed_failing_test_command_passes`가 인정하는 경로, A7). baseline은 worker가 고르는 부모 커밋이 아니다(B9).
- **RED(`kind=new`만)**: `sha_red ∈ base_oid..HEAD`(first-parent), `git diff base_oid..sha_red`가 profile `test_paths` 안에만 있음(worker 설명이 아니라 diff로 검증, A6). 제어기가 clean checkout verify: 정상 종료(signal·timeout·unavailable 아님, exit 126/127·ENOENT 제외), exit≠0, receipt에 각 test_id가 failed 또는 그 파일이 collection `error`, 실행 테스트 수 ≥1. `red.test_blobs`에 test_id가 속한 파일 blob 기록.
- **GREEN**: `sha_green`(collect 시 task HEAD) receipt에 각 test_id passed ∧ 각 테스트 파일 blob@sha_green == blob@sha_red(new) / blob@base_oid(repair) ∧ `sha_red..sha_green`(new) / `base_oid..sha_green`(repair)에 non-test 경로 변경 ≥1. 테스트 blob이 바뀌면 RED 무효 → worker가 새 RED 커밋을 내야 한다. 이 결속 실패는 `policy.integrity: warn`을 타지 않는다 — `evidence.test_first` 부재로 node `produces`가 미충족일 뿐이다(A6·B9).
- **sha 지명**: spool `red_candidate: <sha>`(hook 기록, untrusted, 라우팅 힌트). 지명 없고 composition이 `test_first`를 요구하면 `base_oid..HEAD`에서 test-only 커밋을 오래된 순으로 `policy.max_red_probes`(기본 2)까지 probe(B10).
- **sha 결속**: RED·GREEN fact는 sha에 결속(INV-5), attempt는 provenance. crash→attempt+1이 같은 sha의 RED를 무효화하지 않는다(#3의 "재진입 무효"는 에이전트 작성 artifact 규칙; plan_rev 변경은 downstream 무효화 그대로).
- **CI 유예(1단계 미지원)**: profile의 **필수** gate가 `execution: ci`면 `start`가 rc 2 `ci_gate_unsupported`로 거부(run·claim·ws 잔류 없음 #81). 선택 ci gate는 판정 무영향(#382 optional과 동일). 6단계 push-watch 이관 때 `ci_watch` node가 `evidence.ci {repo, sha, check_id, conclusion, observed_by, observation_seq}`를 만들고, behavior-preserving은 `approval.change_kind(authorized_by=human|ci)` 또는 profile 고정 선언으로만(에이전트 artifact 선언 금지 — AGENTS.md 자기 신고). #255 원문 제외 조건 전부 보존: `kind=repair`(implement-fix 상당)에 유예 없음, 같은 sha에 관측된 로컬 실패가 있으면 유예 없음, 로컬 필수 gate가 섞이면 유예 없음, CI fact는 GREEN sha에만 결속(RED sha 재사용 금지, INV-5)(A8·B8). DONE 전 CI fact 생산자가 없으므로 1단계에서 "CI fact 없이 done 불가"는 도달 불능이었다 — r0 철회.

**지키는 원장**: #102·#326·#378 유지(관측 실패 요구를 제어기 verify로), #3 유지(sha 결속으로 표현), #255 **변경**(유예 자체를 6단계로; RED-first·로컬 gate는 유지·강화), #285 관찰 해소(126/127 비RED), #118 유지(`kind=test` 동명 매칭).
**guard**: `test_red_requires_controller_verify_at_test_only_sha`, `test_red_test_blob_must_be_unchanged_at_green`, `test_green_requires_non_test_change_since_red`, `test_repair_kind_uses_failing_baseline_at_base_oid`, `test_shell_not_found_exit_is_unavailable_not_red`, `test_red_survives_attempt_increment_at_same_sha`, `test_start_refuses_required_ci_only_gate`, `test_self_declared_behavior_preserving_never_skips_test_first`, `test_spool_red_candidate_is_routing_hint_not_evidence`.
**기각한 대안**: 같은 식별자 RED→GREEN만(r0) — `assert False`→`assert True`로 코드 0줄 통과. "부모 커밋 부재" baseline — 기존 실패 테스트 복구 불가·worker 선택값. CI 유예를 1단계에 둠 — fact 생산자 없음·자기 선언 의존.

## G4 — gate 경로 pin vs 프로젝트 도구 (#286·#377·#333·#177·#368·#14·#131)

**추천: r0 철회(리뷰 B11 critical·A9·A10). `start` 시 leader에서 도구를 해석해 절대 경로를 pin하면 verify가 leader의 코드를 검사한다**(editable install `.pth`가 `<leader>/src`를 가리킴; #286 guard `test_runner_uses_checkout_environment_with_leader_profile_declarations`는 leader `uv.lock`이 checkout 환경을 고르면 안 된다고 단정; 대응표 #286 유지와 모순). 실행 파일을 3등급으로 나눈다.

- **(i) kit 소유 실행 파일**(hook·판정기·vendored 도구·launcher): kit.json sha256 pin, 실행 전 검증, `python -P`(#333), portable launcher(#177). PATH 탐색 금지.
- **(ii) host toolchain**(git·python·uv·node): 설치기가 install 시 해석한 경로+digest를 kit.json에 기록(v1 Python pin 방식, #368). 제어기·gate는 기록된 것만 실행. 불일치는 hook integrity 위반 또는 `gate_unavailable`이지 drift 차단이 아니다(B13).
- **(iii) 프로젝트 도구 — 환경은 verify checkout 안에서 대상 sha로부터 만든다.** `uv.lock`@sha 존재 → 그 checkout에서 `uv sync --frozen`(uv는 (ii) pin, `UV_CACHE_DIR`는 runtime root 아래 run 범위, `policy.network: deny`면 `--offline`; 실패는 `gate_unavailable`). toolchain digest = sha256(`uv.lock`@sha) ⊕ uv digest ⊕ python digest → §9 캐시 키의 기존 자리. lock 없음 → 선언 PATH 명령(#286 3계층)이되 **self-import 검사**(선택 인터프리터로 프로젝트 패키지의 `__file__`이 checkout 아래인지) 통과 시만, 아니면 `gate_unavailable`. 명시 argv(uv·Poetry·custom)는 변환하지 않되 같은 self-import 검사(`[추정]` Poetry 환경은 프로젝트 경로 키라 clean checkout에서 새로 만들어진다). checkout `.venv` 계층은 clean detached checkout에 존재할 수 없으므로 **공집합**(대응표 #286 비고에 기재, 변경 아님). 다른 lockfile(poetry.lock·package-lock)은 profile `provision` 선언으로 5단계.
- `policy.pinned`에는 digest·checkout 상대 경로만(#14·#131; `af export` 아티팩트). toolchain 변화는 캐시 miss + `toolchain.observed` fact, **차단 없음**(r0 `blocked(toolchain_drift)` 철회 — 사용자 `uv sync`로 run이 멈추는 v1에 없던 차단, B12). run 중 task가 `uv.lock`을 바꾸면 그 sha의 digest가 달라질 뿐이다(A10). drift·RED 실행은 `continue` 관측에서, `next()` 밖(INV-1).
- AGENTS.md L23 문구 → "gate·hook 경로에서 (i)·(ii)의 미pin 실행 파일을 실행하지 않는다. 프로젝트 도구는 대상 sha의 lockfile에서 provisioning한다."

**지키는 원장**: #286·#377 유지(checkout 환경 분리, 명시 argv 미변환), #333·#177·#368 유지, #14·#131 유지.
**guard**: `test_verify_environment_is_built_from_the_sha_not_the_leader`(leader editable install이 import되지 않음), `test_leader_uv_lock_does_not_select_checkout_environment`, `test_project_tool_runs_in_checkout_environment`, `test_self_import_outside_checkout_is_unavailable`, `test_no_unpinned_executable_in_gate_path`(3등급 열거), `test_toolchain_change_is_cache_miss_not_block`, `test_policy_pinned_has_no_absolute_paths`.
**기각한 대안**: start 1회 해석·절대 경로 pin(r0). launcher 파일 digest만(site-packages·`.pth` 밖). `toolchain_drift` 차단.

## G5 — gate 실행 불가 (#378·#382·#119·#127)

**추천**: `unavailable` = exec **이전** 실패(argv exec, 셸 없음: `ENOENT/EACCES/ENOEXEC`) 또는 G4 provisioning 실패(`uv sync`·self-import·(ii) digest 불일치). gate 명령이 셸·스크립트 래퍼라 exit 126/127로 나타나면 역시 `unavailable`(실패도 RED도 아님, #285 해소, B12). timeout은 계속 실패(`error`, #382·#119). 필수 gate unavailable → `blocked(gate_unavailable)`, attempt·fix round·review round 비소비, 복구 명령 통과. 선택 gate unavailable → 판정 무영향, 기록만. RED·GREEN은 unavailable에서 도출하지 않는다.

**지키는 원장**: #382 유지, #378 변경(제어기 verify) 유지, #119·#127 유지.
**guard**: `test_unavailable_required_gate_blocks_without_consuming_attempt`, `test_unavailable_optional_gate_does_not_block`, `test_shell_not_found_exit_is_unavailable_not_red`, `test_verify_timeout_is_failure_not_unavailable`, `test_provisioning_failure_is_unavailable`.

## G6 — done의 2+ reviewer vs 1단계 범위 (#30·#25·#28·#33·#179·#406·#197·#314·#321·#232·#344)

**추천: 1단계에 `multi_review` launcher 계약 + reviewer·verify용 Linux sandbox(Landlock 최소 profile 2종)를 포함한다(결정 D2, 추천 A).**
- launcher 계약: 2+ 독립 verdict(#30·#25), per-angle artifact·provenance·원문 argv 금지(#180·#206·#232), Codex project instruction 비활성(#344), `--safe-mode`/`--ephemeral`, timeout pgid 종료(#33·#179), stub 산출물 승인 불가(#33), 잘못된 pool 전체 확장 금지(#179).
- reviewer는 verify와 같은 **detached 임시 checkout(리뷰 대상 sha)**에서 돌고 `evidence.review.tree_hash = sha`(live ws 읽기 없음 → TOCTOU 제거, B15).
- reviewer sandbox = checkout read-only + host 설정 디렉터리 거부(#197) + `<checkout>/.agent-flow` 거부(#314) + symlink 이름·target 보호(#321). verify sandbox = 임시 checkout과 run 범위 캐시 안에서만 쓰기. 둘 다 "쓰기 거부 목록" 형태라 Landlock으로 표현 가능 `[추정]`; worker용 write_scope glob profile은 3단계 그대로.
- backend 없음 → launchable reviewer 빈 목록(#406 F1) → `blocked(review_unavailable)` + start 배너 경고. 판정 불능 재시도 1회 규칙(§9) 유지.
- r0의 "verifying 정지안" 기각 사유 정정: INV-1~6은 done에 특유하지 않다(B14). 진짜 이유는 1단계 종료 조건(§16 `verify-done` exit 0)과 #30 guard가 실제 reviewer 경로를 요구하는데 Linux CI에 provider sandbox가 없으면 도달 불능이라는 것(A11·B14). 대응표 #197·#321 행이 이미 "1단계: 제어기 verify가 sandbox 안에서 실행"을 요구하므로 sandbox 자체는 1단계 부담이다.

**지키는 원장**: 위 전부 유지. #406 F1 유지.
**guard**: `test_done_requires_two_independent_reviewer_approvals`, `test_reviewer_reads_detached_checkout_at_reviewed_sha`, `test_reviewer_sandbox_is_read_only_and_denies_host_config_dirs`, `test_no_sandbox_backend_means_no_launchable_reviewer_and_review_unavailable`, `test_stub_reviewer_output_never_counts_as_approval`.
**기각한 대안**: 1단계 done = verifying 정지(종료 조건 미충족). sandbox 전부 3단계(Linux CI에서 done 불능).

## G7 — blocked 안내 명령 (#80·#73·#169·#290·#291·#218·#167)

**추천**:
- blocked·drift: `next_command = af status --worktree <int>`(읽기 전용, #80·#73). `approval_command`는 **status 축 drift에만** `af continue --worktree <int> --approve <token>`(token = (run, observation_seq, 보고 digest) 결속 → #169 "보고된 상태만"). HEAD 축·`run_commits`·`repo_metadata_tampered`·`hook_integrity`: approval_command 없음.
- pause(표시 artifact 승인 대기): `next_command = af continue --worktree <int>`(실행해도 같은 pause, #291), `approval_command = next_command + ' --approve <token>'`.
- §5 L182 합성 규칙 정정: "`approval_command`는 항상 `continue --approve <token>`; `next_command`는 pause에서 `continue`, blocked·drift에서 `status`"(r0처럼 `status`만 두면 `status --approve`가 합성되거나 ack 입구가 사라진다 — v1 `test_acknowledged_leader_drift_rebaselines_the_reported_state`는 차단 메시지가 해제 수단을 들고 있어야 한다고 단정, B16).
- `status` 쓰기 0의 범위: ledger·run-state·claim·checkout 바이트 쓰기 없음, 모델 호출 없음, checkout 생성·복원 없음(#218). runtime root 아래 성능 캐시(tripwire stamp cache #167) 쓰기는 허용하되 Decision 입력이 아니다. `cost.call`과의 관계는 G20.

**지키는 원장**: #80·#73·#169·#290·#291·#218·#167 유지.
**guard**: `test_drift_guidance_points_to_read_only_status`, `test_status_writes_no_ledger_claim_or_checkout_bytes`, `test_status_axis_drift_offers_approval_command_bound_to_report`, `test_head_axis_drift_has_no_approval_command`, `test_next_command_never_carries_the_approve_token`.
**기각한 대안**: `next_command=status`만(ack 입구 소실). `continue`를 blocked 안내로(#80 위반).

## G8 — profile 선택 (#236·#238·#81)

**추천**: v1 선택 규칙(`AGENT_FLOW_PROFILE` 최우선 → 명시 → `auto` 설치 탐지 → unknown env generic fallback; unknown kit 오류; malformed 진단 구분; config_root/worktree root 분리; 다중 profile group 소유권)을 `start`에서 1회 적용. `bundle.pinned.profile = {digest(원문 바이트), selected_by: env|explicit|auto, env_value|null, fallback_reason|null, config_root, groups[]}`(B17·A). `status`/`continue`/`verify-done`은 pin만 읽고 env를 재해석하지 않는다(INV-1). malformed → `start` rc≠0, run·claim·ws 잔류 없음(#81).

**지키는 원장**: #236 변경(1회 선택 후 pin — 선택 입력은 기록으로 보존), #238·#81 유지.
**guard**: `test_status_and_verify_done_use_the_profile_pinned_at_start`, `test_start_records_profile_selection_inputs`, `test_malformed_profile_fails_start_without_run_residue`, `test_env_profile_change_after_start_does_not_change_decision`.

## G9 — `af` alias (#368·#372·#151·#222)

**추천**: `af`는 설치 launcher 파일 `<leader>/.agent-flow/bin/af`(MANAGED 목록·kit.json digest·interpreter pin, `agent-flow` launcher와 같은 내용)로 두고, `_launcher_as_bare`가 그 경로를 bare로 접는다. argv[0] bare 인식 집합을 {`agent-flow`, `af`}로 **열거**하되 `_LIFECYCLE_COMMANDS`(4 동사)는 불변 — `test_lifecycle_exemption_stays_narrow`에 이름 집합과 동사 집합을 둘 다 고정(B18). 이름 충돌 위험(짧은 `af`가 다른 도구와 겹치면 그 도구의 `status|start|run|continue` 호출이 면제됨)은 §6에 기록하고 수용한다 — 면제는 그 네 동사에만 걸리고 경로형 인자는 CLI(`_foreign_checkout_target`)가 거부한다.

**지키는 원장**: #372·#368·#151 유지, #222 유지(면제 동사 불변).
**guard**: `test_af_and_agent_flow_launchers_are_judged_identically`, `test_lifecycle_exemption_stays_narrow`(이름 {agent-flow, af}·동사 4개), `test_replaced_af_launcher_content_is_detected`.

## G10 — Python 하한 (#329)

**추천**: 런타임 `requires-python >= 3.11`; CI matrix 3.11(`python-minimum` job, **required check**) + 3.12; 개발 컨테이너 3.12. launcher·relay는 `PYTHON`·`PYTHON_EXECUTABLE`·`VIRTUAL_ENV`·PATH 후보 중 3.11 미만을 건너뛰고 적격 후보가 없으면 하한과 시도 후보를 진단에 표시(#329). §16.1에 병기(B19·A).
**guard**: `test_python_metadata_matches_runtime_minimum`, `test_launcher_skips_python_below_minimum_with_diagnostic`, `test_python_minimum_job_is_required`(CI 정책).

## G11 — 리뷰 diff 기준 (#208·#159·#142·#116)

**추천**:
- task 리뷰 `base_oid..HEAD`, run 리뷰 `integration_base_oid..int HEAD`. worker 브랜치는 base에서 **선형**이어야 한다(`git rev-list --merges base..HEAD` 비어 있음, base가 HEAD의 조상) — 아니면 `task.failed(history_not_linear)`(attempt 소비; sandbox는 자기 ws 안 `git merge`를 막지 못하므로 외부 커밋 유입 차단은 이 조건뿐, B15). 1단계는 `integration_base_oid..int HEAD`에 같은 조건.
- `integration_base_oid` 결정: 새 integration ws = profile 선언 base의 OID(#159, 구성상 run 커밋만 포함). `--reuse-existing-worktree`(#116) 채택 시에만 v1 #208 규칙(선언 base + 그 upstream 후보 중 가장 descendant인 merge-base, 순서 증명 불가면 이미 통합된 쪽)을 `start`에서 **1회** 적용해 OID와 `base_selected_by`를 pin(A13). 이후 live ref 재해석 없음(INV-1).
- reviewer checkout은 G6(detached sha).

**지키는 원장**: #208 변경(계산은 adopt 시 1회, 이후 pin — 대응표 비고 갱신), #159·#142·#116 유지.
**guard**: `test_review_diff_base_is_pinned_base_oid`, `test_reuse_existing_worktree_pins_most_descendant_upstream_merge_base`, `test_worker_branch_with_merge_commits_is_not_integrated`.
**기각한 대안**: merge-base 계산 전부 제거(r0) — 채택 checkout의 stale base가 그대로 고정됨. 매 리뷰 live 재계산 — INV-1 위반.

## G15 — profile YAML 거부 (#300)

**추천**: v1 profile 계열(설치본·배포본·capability·`.local.yaml`·leader tripwire 선언) 거부 규칙을 1단계 guard로: 중복 키·비문자열 키·YAML merge → 파일·줄·키를 담은 오류로 중단, tripwire 선언의 키 위반은 선언 오류(전수 sweep으로 접지 않음), 배포 YAML 중복 키 CI 검사. `bundle.pinned.profile.digest`는 파싱 결과가 아니라 **원문 바이트**(pin 뒤에도 거부가 재현, B20). composition·skill manifest는 5단계 validator에 같은 규칙.
**guard**: `test_profile_family_yaml_with_duplicate_or_merge_keys_is_rejected_with_location`, `test_shipped_yaml_has_no_duplicate_keys`, `test_profile_pin_digest_is_over_raw_bytes`.

## G17 — integration ws 단계와 1단계 worker 배치 (#6·#126·#142·#153·#161·#323·#116)

**추천**: §20 표 정정.
- **1단계**: `start`가 integration ws 생성·v1 형식 claim(중앙 루트 #6·#153·#161, 조회 fail-closed #126, 원자적 manifest #323, machine config copy 안전 규칙 #142, `--reuse-existing-worktree` #116). **worker = integration ws(bound, v1 claim)**; int 브랜치는 1단계에서 worker-writable; verify·리뷰는 int HEAD sha; 선형성 검사는 `integration_base_oid..int HEAD`(G11). tripwire는 bound라 유효(G2). "reserve-then-spawn"의 1단계 의미는 이 단일 worker(호스트 세션 또는 int ws에 띄운 `claude -p` 1개)에 한정.
- **3단계**: task ws(`base_oid`)·`refs/heads/af/<run>/<task>/`·int 브랜치 제어기 전용·병렬·v2 정리 계약·worker launcher.
- guard 이름에 단계를 붙인다: `test_stage1_worker_commits_land_on_int_branch_and_verify_uses_int_head`, `test_stage3_int_branch_is_written_only_by_controller`(B21). 1단계 fixture에서 "int는 제어기만 쓴다"를 단정하지 않는다.
**guard(1단계)**: `test_workspaces_land_in_central_root_not_leader_parent`, `test_listing_failure_never_degrades_to_empty_and_blocks_removal`, `test_manifest_publish_failure_preserves_ownership_and_base`, `test_machine_config_copy_never_overwrites_or_escapes`, `test_failed_start_leaves_no_claim_or_binding`.

## G19 (신규, 리뷰 B3) — ref·working tree를 건드리지 않고 git의 답을 바꾸는 메타데이터

**공백**: `refs/replace/`, `objects/info/alternates`, `objects/info/commit-graph`, `info/grafts`, `shallow`. worker가 `git replace <sha> <evil>`을 만들면 제어기의 `git worktree add --detach <sha>`는 `<evil>`의 트리를 꺼내고 `rev-parse HEAD`는 `<sha>`를 돌려준다 → `evidence.verify(tree_hash=<sha>)`가 다른 내용을 검증한 기록이 된다(INV-5 공동화). commit-graph는 generation number로 `merge-base --is-ancestor`(G2 조건 b, §7.5 조상 증명)에 답한다 `[추정]`. 원장에 해당 항목 없음 — 회귀가 아니라 신규. 1단계(worker sandbox 없음)에서 즉시 열려 있다.
**추천**:
- 제어기의 **모든** git 호출(관측·뮤테이션·verify checkout) env에 `GIT_NO_REPLACE_OBJECTS=1`, `-c core.commitGraph=false`, `GIT_GRAFT_FILE=/dev/null`(§7.2 L230 env 목록에 추가).
- `start`: `shallow` 존재 → 거부(§16 `fetch-depth: 0` 전제와 일치, reftable·worktreeConfig 거부와 같은 자리). `refs/replace/`·`objects/info/alternates`·`info/grafts`의 현재 내용 digest를 `run.created`에 pin.
- `continue`/`status` 관측이 같은 집합의 digest를 fact로 남기고 변화 시 `blocked(repo_metadata_tampered)`, 승인 불가, 복구 명령 통과(G2 보안 digest 축).
- sandbox `objects/` 허용에서 `objects/info/` 제외(§7.2 L229).
**guard**: `test_replace_ref_cannot_change_the_verified_tree`, `test_controller_git_ignores_commit_graph_replace_and_grafts`, `test_repo_metadata_change_blocks_but_recovery_passes`, `test_shallow_repo_is_refused_at_start`.

## G20 (신규, 리뷰 A12) — `status` 무쓰기 vs "모든 CLI 호출에 cost.call"

**검증 결과**: §16.2 L410의 `cost.call` 필드(`model, effort, input_tokens, cached_input, output_tokens, usd|null`)는 모델 usage이고 "controller·worker·reviewer·router"는 모델 호출의 종류다. 즉 "모든 CLI 호출"은 **모델 CLI 호출**(`claude -p`·`codex exec`·router)을 뜻하며 `af status` 같은 제어기 명령이 아니다. 실제 충돌이 아니라 문구 모호성.
**추천**: §16.2·AGENTS.md L29를 "모든 **모델 CLI** 호출에 `cost.call`"로 명확화. 기록 주체는 그 프로세스를 spawn한 제어기(collect 시, single-writer 유지). `status`/`next`/`fsck`/`metrics`/`cost`/`export`/`verify-done`은 모델 호출이 없고 ledger 쓰기도 없다(G7). 미가격 `null`, 0 아님(#260).
**guard**: `test_status_makes_no_model_call_and_writes_no_ledger_record`, `test_every_spawned_model_cli_has_a_cost_call_record_or_null`.

---

## 결정 필요

| # | 항목 | 옵션 | 추천 | 트레이드오프 |
|---|---|---|---|---|
| D1 | INV-3 처분·AGENTS.md 문구 | (a) INV-3 문자 유지 → #89 **변경** 표기 + 재시작·보존 계약 신설 / (b′) INV-3′ 채택 | **(b′)**. AGENTS.md 문구: "INV-3 v2 프로세스는 run 수명 동안 leader의 보호 집합(working tree·index·HEAD·브랜치 ref·reflog·config·hooks; `.agent-flow/` 런타임 경로 제외)에 쓰지 않는다(DONE 후 단일 ff 제외). Decision 입력은 pin된 OID와 ledger뿐이다. leader 변화는 #165 3조건 + run_commits 필요조건으로 분류하고 HEAD 축은 승인 불가다." | (a)는 사용자 pull 1회로 영구 blocked, 해제 명령은 면제 확대. (b′)는 보호 집합 열거·관측 축 3개·guard 9개를 1단계에 추가 |
| D2 | G6 1단계 범위 | **A** Landlock 최소 profile 2종(reviewer read-only·verify 쓰기 제한)을 1단계로, Linux CI에서 실제 2+ reviewer로 done 도달 / **B** 1단계 종료 조건을 "Linux: `blocked(review_unavailable)` exit 2가 결정적 / seatbelt: exit 0"으로 쓰고 done 경로 guard는 fixture reviewer(실제 subprocess) | **A**. 근거: §16.1 Landlock 1순위, 대응표 #197·#321이 이미 1단계 verify sandbox 요구, §16 CI 종료 조건 | A는 1단계 PR 범위 증가(Landlock 실측 미검증 §21). B는 1단계가 Linux에서 done을 증명 못 하고 fixture는 제품 reviewer launch를 증명 못 함(A11) — B 채택 시 종료 조건 문구를 반드시 고친다 |
| D3 | 강제 모드에서 status 축·비ff HEAD 비차단(리뷰 B7) | (i) v1 규칙 유지(모든 모드) / (ii) `require_write_enforcement`가 fact로 충족된 run에서는 `leader.changed` 감사 fact만, 무강제 모드는 v1 그대로 | **1단계는 (i)**, (ii)는 3단계 sandbox 도입 때 별도 결정(#169·#170 변경 표기 필요) | (i) 비용 명시: 사용자가 leader에서 계속 편집하면 ack마다 run이 멈춘다(수 시간 자율 run에서 반복). (ii)는 sandbox 아래 탐지 기여 0인 차단을 없애지만 원장 2건 변경 |
| D4 | G3 CI 유예 | (i) 1단계 미지원: `start`가 필수 ci-only gate 거부 / (ii) verify 시점 `gate_unavailable`로 흡수 | **(i)** | (i)는 조기·결정적이나 #255 대응표를 유지→변경(6단계)으로 바꿔야 함. (ii)는 worker 작업 뒤 늦게 막힘 |
| D5 | AGENTS.md L23·L29 문구 | G4 3등급·G20 모델 CLI 한정 | 본문 문안 그대로 | 없음(명확화) |

## 채택 시 대응표 수정 목록

#255 유지→**변경**(6단계; RED-first·로컬 gate는 유지), #286 비고(lock provisioning@sha / `.venv` 계층 공집합 / PATH+self-import), #208 비고(adopt 시 1회 선택 후 pin), #89·#165 비고(INV-3′·run_commits 필요조건), #169 비고(ack `authorized_by` 사람·worker 거부), #382 비고(unavailable 분류 확장), #406 비고(1단계 Linux Landlock 최소 profile, D2), #170 비고(D3 결과), ⚠ 해소: #30·#80·#86(1단계 bound 명시)·#89·#102·#165·#169·#170·#236·#255·#286·#300·#326·#329·#368·#377·#382. §18.2에 G19·G20 행 추가.

---

## 리뷰 지적 처분표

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
