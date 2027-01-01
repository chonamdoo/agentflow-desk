# 1단계 공백 추천안 r0 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/stage1-gaps-recommendation.md` r0. 처분은 r1 끝의 "리뷰 지적 처분표".

# 적대적 리뷰 — `docs/design/proposals/stage1-gaps-recommendation.md` (r0)

리뷰어: Fable 5.1. 입력: 추천안 r0, 설계 v2.2(`docs/design/agent-flow-v2-design.md`), `docs/regression-ledger/v2-mapping.md`, `references/v1@b421c977/{regression-ledger/ledger.md,guards-index.md,tests/,hooks/,AGENTS.md}`, `AGENTS.md`. 저장소 파일은 읽기만 했다. 줄 번호는 모두 현재 파일 기준. `[추정]`은 코드·문서에서 도출했으나 실행으로 확인하지 않은 것.

약어: 추천안 = `docs/design/proposals/stage1-gaps-recommendation.md`, 설계 = `docs/design/agent-flow-v2-design.md`, 원장 = `references/v1@b421c977/regression-ledger/ledger.md`, 대응표 = `docs/regression-ledger/v2-mapping.md`, v1 tests = `references/v1@b421c977/tests/`.

---

## 1. critical / G2 / "worker 턴 중 관측된 변화는 worker 귀속" 규칙은 건전하게 구현할 수 없고, 구현하는 두 방식 모두 #89 회귀 또는 §9 "spool은 gate 입력 아님" 위반이다

**주장**: 추천안 L16의 3번째 귀속 규칙은 (a) 관측자가 없거나, (b) 관측자가 있으면 창이 worker 수명 전체가 되어 사용자의 정상 pull이 `blocked(leader_head_drift)`·승인 불가로 끝난다. 추천안 L21이 (a)안을 기각한 이유("정상 pull 한 번으로 run이 영구 blocked")가 그대로 자기 규칙에 적용된다.

**근거**:
- 추천안 L16: "`worker.turn_started~turn_ended` 창 안에서 tripwire가 본 leader 변화는 3조건을 만족해도 drift … 사용자 동시 pull의 오탐은 blocked로 끝나므로 안전 쪽".
- 원장 #89 L87: "pull 같은 정상적인 leader 변화로 워커가 멈추면 안 된다". 그 guard `tests/test_host_write_boundary.py:2086` `test_a_normal_leader_pull_does_not_stop_the_worker`는 **세션이 bound된 채(= worker 활동 중)** leader를 fast-forward하고 그 뒤 worker 쓰기가 계속 허용됨을 단정한다. 즉 v1 계약의 fixture 자체가 "worker 창 안의 사용자 ff"다. 추천안 규칙은 이 fixture에서 drift를 선언한다.
- 관측자 (a): v1 tripwire는 worker 세션의 PostToolUse hook이다(`references/v1@b421c977/hooks/worktree-tripwire.py:65-84`, exit 2로 명령을 막을 뿐 fact를 남기지 않음). 설계 §6 L209 "hook은 state root에 쓸 수 없다 … spool(untrusted)", §9 L283 "`evidence.command(trust=untrusted)` … gate 입력이 아니다". 따라서 "tripwire가 본 변화"는 spool 기록이거나 worker 종료 코드이고, 둘 다 `blocked` 판정의 입력이 될 수 없다(AGENTS.md "에이전트 자기 신고를 완료 증거로 쓰지 않는다"의 반대 방향이지만 같은 원칙: 에이전트 쪽 프로세스가 만든 기록으로 run 상태를 바꾸지 않는다).
- 관측자 (b): 제어기가 직접 보는 시점은 `worker.started`·collect·`continue`뿐(설계 §8.1 L261-263, §9 L284 "실행 시점은 `continue`"). `claude -p` worker는 프로세스 수명 = 한 턴이므로(§8.1 L263 `turn_started`는 첫 spool/transcript 이벤트) 창 = worker 수명 `[추정: turn_ended 트리거는 설계에 미기술]`. 수십 개 병렬·수 시간 run에서 "worker가 하나도 안 도는 창"은 사실상 없다 → 사용자의 모든 pull이 blocked.
- (c) 시각으로 창을 가르면: reflog·commit timestamp는 커미터 env(`GIT_COMMITTER_DATE`)로 위조 가능하고, 관측 fact가 벽시계에 의존한다(INV-1 "시계를 직접 읽지 않는다"의 정신 위반; fact는 결정적이지만 재현 불가).

**대안**: 3번째 규칙을 삭제한다. 위장 ff 차단은 시간이 아니라 **기전**으로 한다.
1. sandbox 거부 집합에 3조건 판정이 의존하는 leader 쪽 git-private 파일을 명시(항목 2 참조). `git -C <leader> merge --ff-only <worker-branch>`는 `<common>/logs/HEAD`·`<common>/index`·leader working tree 쓰기에서 실패한다.
2. HEAD 축에 **4번째 필요조건** 추가: `old_head..new_head`의 커밋 중 이 run의 ref(`refs/heads/af/<run>/*`, `refs/heads/int-<run>`) tip에서 도달 가능한 것이 하나라도 있으면 `blocked(leader_head_drift, kind=run_commits)`·승인 불가. "worker 코드가 사용자 ff로 위장해 leader에 들어가는 경로"를 기계적으로 닫는다. #165 L100 "세 조건이 모두 성립할 때만 허용"은 필요조건이므로 조건을 더하는 것은 면제 확대가 아니라 축소다. v1 guard(`tests/test_worktree_isolation.py:1509`, 사용자 커밋)는 run ref가 없으므로 그대로 통과한다.
3. 잔여(무sandbox + 동적 경로 + leader에서 직접 커밋)는 v1이 #165에서 수용한 구멍이며, INV-3′(2)로 run 판정에는 무해함을 **명시**한다. "안전 쪽" 오탐으로 덮지 않는다.
4. guard 교체: `test_leader_ff_during_worker_turn_is_attributed_to_worker` 삭제 → `test_leader_ff_that_contains_run_commits_is_head_drift`, `test_worker_cannot_write_leader_reflog_under_sandbox`.

## 2. high / G2 / INV-3′(1)의 무쓰기 집합에 reflog(`logs/`)가 없고 "refs"의 범위가 정의되지 않아, 해석에 따라 reflog 위조가 열리거나 정상 동작·사용자 fetch가 drift로 잡힌다

**주장**: 3번째 조건의 증거는 `<common>/logs/HEAD`인데 추천안 L11의 집합은 `working tree·index·refs·config·hooks/`뿐이다. 반대로 "refs"를 `<common>/refs` 전체로 읽으면 추천안 L19의 guard(`leader 전체 digest 동일`)가 run의 정상 동작에서 실패한다.

**근거**:
- v1 `tests/test_worktree_isolation.py:1523-1541` `test_tripwire_detects_a_head_move_the_leader_never_recorded`: `.git/logs/HEAD` 마지막 줄을 지워 "leader가 기록하지 않은 이동"을 재현한다 → 조건 3 = main worktree의 HEAD reflog.
- 설계 §7.2 L229: worker 허용 집합 "worker worktree 전용 gitdir(`index`, `HEAD`, `logs/HEAD`, `ORIG_HEAD`) + `objects/` + `refs/heads/af/<run>/<task>/`와 그 `logs/`". 파일 **이름**(`logs/HEAD`)으로 허용을 구현하면 `<common>/logs/HEAD`(leader의 것)도 열린다. 디렉터리(`<common>/worktrees/<name>/`) 단위여야만 안전한데 추천안·설계 어디에도 그 구분이 없다.
- 설계 §7.2 L230 "leader snapshot에 `refs/`·`config` digest 추가" + 추천안 L19 "leader 전체 digest 동일": worker 커밋마다 `<common>/refs/heads/af/…`·`<common>/logs/refs/heads/af/…`·`<common>/objects/`가 바뀌고, `git worktree add`마다 `<common>/worktrees/`가 바뀐다. 사용자 `git pull`의 fetch 단계는 `refs/remotes/*`·`FETCH_HEAD`를 바꾼다 → HEAD 축이 통과해도 refs digest가 달라져 #89 false block.
- 원장 #170 L166·#163 L99: 예외는 `.DS_Store` 하나, `tracked-only`는 ignored만 좁힘 — 이 둘은 working tree 축 규칙이고 git-private 집합의 정의가 아니다.

**대안**: 보호 집합을 열거한다. 무쓰기(sandbox 거부 + tripwire 보안 digest): `<common>/HEAD`, `<common>/index`, `<common>/logs/**`, `<common>/refs/**`에서 `refs/heads/af/<run>/**`·`refs/heads/int-<run>`·`refs/remotes/**` 제외, `packed-refs`, `config`, `hooks/`, `info/`, `objects/info/**`. 관측 축: HEAD 축 = (브랜치명, oid, `logs/HEAD` 마지막 항목) / status 축 = v1 sweep / 보안 digest = `config`·`hooks/`·`info/`·`objects/info/`. `refs/remotes/**`·`FETCH_HEAD`·`objects/`·`worktrees/`는 어느 축에도 넣지 않는다. 추천안 L19 guard의 "leader 전체 digest"를 이 정의로 고친다.

## 3. high / G2(빠뜨린 공백) / ref·working tree를 건드리지 않고 git의 답을 바꾸는 메타데이터(`refs/replace`, `objects/info/alternates`, `objects/info/commit-graph`, `info/grafts`, `shallow`)가 어느 차단에도 없다 — 1단계(sandbox 없음)에서 INV-5가 비어 버린다

**주장**: 추천안 G2는 leader 변화만 다루고, 제어기 git 호출이 읽는 공유 메타데이터는 다루지 않는다. worker가 `git replace <sha> <evil>`을 만들면 제어기의 `git worktree add --detach <sha>`는 `<evil>`의 트리를 꺼내고 `rev-parse HEAD`는 `<sha>`를 돌려준다. `evidence.verify/tree(tree_hash=<sha>)`는 다른 내용을 검증한 기록이 된다.

**근거**:
- 설계 §9 L284 verify = "커밋된 sha를 임시 clean checkout(`git worktree add --detach`)", INV-5 L166 "tree_hash가 대상 sha와 같지 않으면 매핑에 쓰지 않는다" — sha 이름은 같고 내용이 다른 경우를 막지 못한다.
- 설계 §7.2 L230 제어기 git env는 `core.fsmonitor=false -c core.hooksPath=/dev/null`·`GIT_OPTIONAL_LOCKS=0`·C locale뿐. replace ref·commit-graph·grafts 무력화가 없다.
- 설계 §7.2 L229 worker에 `objects/` 전체 허용 → `objects/info/alternates`·`objects/info/commit-graph` 쓰기 가능(3단계). 1단계는 sandbox 자체가 없고(§20 L508) worker가 integration ws에서 돌므로 `<common>/refs/replace/` 쓰기도 가능.
- `objects/info/commit-graph`는 generation number로 `merge-base --is-ancestor`를 답한다 `[추정: git은 checksum만 검증하고 내용은 신뢰]` → G2 조건 2(조상 관계), §7.5 L248 "HEAD가 int 브랜치의 조상" 정리 증명이 조작 가능.
- 원장에 해당 항목 없음 → 회귀가 아니라 **신규 공백**.

**대안**: 제어기의 모든 git 호출(관측·뮤테이션·verify checkout)에 `GIT_NO_REPLACE_OBJECTS=1`(또는 `-c core.useReplaceRefs=false`), `-c core.commitGraph=false`, grafts 무시(`GIT_GRAFT_FILE=/dev/null` `[추정: env 이름]`). sandbox `objects/` 허용에서 `objects/info/` 제외. `continue` 관측이 `refs/replace/`·`objects/info/alternates`·`shallow`·`info/grafts`의 digest를 fact로 남기고 변화 시 `blocked(repo_metadata_tampered)`(복구 명령 통과). guard: `test_replace_ref_cannot_change_the_verified_tree`, `test_controller_git_ignores_commit_graph_and_replace_refs`.

## 4. medium / G2 / INV-3′(2) "run의 정확성은 leader에 의존하지 않는다"는 과장이다 — 실행 표면(hook·launcher·profile·harness ledger)은 leader working tree 안에 있고, 그 때문에 추천안의 guard `test_v2_processes_never_write_leader`는 정의대로면 실패한다

**근거**:
- 설계 §13 L359 "hook·launcher는 bundle이 아니라 leader 설치본에서 실행"; `references/v1@b421c977/hooks/worktree-tripwire.py:15-22`(install root = `<leader>/.agent-flow`). 설계 §5 L173 harness arm은 ledger를 `<leader>/.agent-flow/runs/<run_id>/`에 둔다.
- v1 `tests/test_worktree_isolation.py:1563-1581` `test_tripwire_ignores_agent_runtime_writes`: `.agent-flow/` 쓰기는 오염이 아님(원장 #100 L106 "agent-flow 자신의 상태 쓰기는 오탐하지 않아야"). 추천안 L19 "leader 전체 digest 동일"은 이 예외를 빠뜨렸다.
- 사용자의 `git clean -fdx`(정상 정리)가 run 도중 `<leader>/.agent-flow/`를 지우면 모든 hook·launcher가 사라진다 — Decision 입력은 안 바뀌지만 run은 진행 불능(hook integrity 위반 → blocked)이고, worker 세션은 guard hook 없이 계속 돈다. "정확성이 leader에 의존하지 않는다"는 문장은 이 경로를 숨긴다.

**대안**: (2)를 "Decision 입력은 pin된 OID·ledger뿐이다. 실행 표면(설치본 `.agent-flow/`)은 leader에 있으며 §15 install 차단 + #100/#103 hook integrity가 고정한다"로 쓴다. INV-3′(1) 무쓰기 집합에서 `.agent-flow/` 런타임 경로(ledger·spool·skills-read)는 제외한다고 명시하고, guard는 그 제외를 fixture에 넣는다.

## 5. medium / G2 / 1단계에서 v1 tripwire hook이 worker 명령을 exit 2로 막은 결과가 attempt 소비·`task.unknown`으로 흡수된다 — leader drift가 Decision 입력은 아니지만 run 결과를 바꾼다

**근거**: `hooks/worktree-tripwire.py:71-84`(exit 2, fact 없음). 설계 §4.2 L156: 관측은 evidenced를 만들지 않고 `failed|unknown`만 낸다. §20 L506: 1단계 worker는 v1 claim을 가진 integration ws에서 돈다 → v1 bound 규칙이 그대로 적용된다. G5(L31)는 gate 불가에만 "attempt 비소비"를 준다.

**대안**: collect가 worker stderr/spool의 tripwire 신호를 **라우팅 힌트**로 읽고, 제어기가 leader를 직접 관측해 drift fact를 남긴 뒤 `blocked(leader_*_drift)`로 간다(attempt 비소비, G5와 같은 규칙). 신호가 없어도 제어기 관측이 drift를 보면 같은 처리. guard `test_leader_drift_during_attempt_does_not_consume_the_attempt`.

## 6. medium / G2 / status 축 ack의 권한 주체가 없다 — v1에서는 worker 세션(에이전트)이 `continue --accept-leader-drift`를 부를 수 있었다

**근거**: v1 `tests/test_runner_smoke.py:855-863` `test_the_advertised_accept_flag_is_a_real_cli_option`는 `main(["continue", "--root", …, ACCEPT_LEADER_DRIFT_FLAG])`를 그대로 호출한다. 추천안 L15는 "사용자 ack"라고만 쓴다. 설계 §13 L363: 승인은 `authorized_by`(사람 채팅 확인/harness/CI principal)와 `recorded_by`를 분리하고 에이전트 독자 승인은 거부.

**대안**: ack = `approval.leader_drift_ack {authorized_by, recorded_by, observation_seq, report_digest}`. attempt token이 env에 있는 프로세스(worker)와 task ws에서의 호출은 거부(`cli._foreign_checkout_target` 분류, #372 L396). 토큰 결속은 항목 11의 `approval_command`로.

## 7. medium / G2 / 강제(sandbox) 모드에서 status 축 차단은 탐지 기여가 0이고 R4("메인은 merge 전까지 무영향")를 무효화하는 상시 false block이다 — 단순화 대안

**근거**: 설계 §0.1 R4 L16; §7.1 L220 `--allow-dirty`(사용자는 dirty leader에서 start하고 계속 편집한다); §7.2 L228 "둘 다 없으면 탐지뿐" — 즉 tripwire는 무강제 모드의 대체물. 원장 #169 L118의 ack 경로는 그 차단이 있기 때문에 필요한 것. v1 run은 phase마다 사람이 끼었지만 v2 run은 수 시간 자율이다.

**대안(변경이므로 원장 #169·#170 비고에 적어야 한다)**: `require_write_enforcement`가 fact로 충족된 run(모든 v2 프로세스가 sandbox 안)에서는 leader status 축·HEAD 축 비ff 변화를 `leader.changed` 감사 fact로만 남기고 차단하지 않는다. 실행 표면(`hooks/`·`config`·`.agent-flow/scripts`)은 #100/#103 hook integrity가 계속 차단. 무강제 모드(N=1 opt-out, G12)에서는 v1 3조건·status ack 규칙을 원문 그대로 유지. 이렇게 하면 #89와의 긴장이 모드 분리로 해소된다. 채택하지 않더라도 현 추천안은 "사용자가 leader에서 계속 일하면 run이 계속 blocked된다"는 비용을 명시해야 한다.

## 8. high / G3 / "CI 유예 … done은 CI 결과 fact 없이 불가"는 CI fact를 만드는 생산자가 DONE 이전에 없어 done 도달 불능을 만든다; "behavior-preserving"은 v1에서 에이전트 자기 선언이다

**근거**:
- 추천안 L25. 설계 §4.1 L131 done 조건에 CI fact 없음. §7.4 L245 "DONE 후: integration 브랜치를 PR 소스로 push(기존 push-watch)" — push·CI 관측은 DONE **뒤**다. 대응표 L125-126(#294·#322 pr-watch는 v1잔류 6단계). §16 L399 CI 모드에서는 run 자체가 CI job이라 "필수 CI check"가 순환한다.
- v1 `tests/test_test_evidence_gate.py:308-315`: `change-kind: behavior-preserving` / `behavior-preserving-reason:`는 phase artifact 본문, 즉 에이전트가 쓴다. 원장 #255 L168도 "behavior-preserving implement phase"를 artifact 선언으로 본다. v2에서 이 선언으로 로컬 RED/GREEN gate를 면제하면 AGENTS.md "자기 신고를 완료 증거로 쓰지 않는다"와 충돌한다(gate 면제는 완료 증거의 대체다).

**대안**: 1단계는 CI 유예를 **지원하지 않는다**고 명시: profile gate에 `execution: ci`가 필수로 선언되면 `start`가 거부하거나 `blocked(ci_deferral_unsupported)`. 유예를 넣을 단계(6, push-watch 이관)에서 (i) `evidence.ci {check, sha, conclusion}` fact 생산자(pre-DONE push 또는 외부 관측) 정의, (ii) behavior-preserving은 `approval.*(authorized_by=human|ci)` 또는 profile 고정 선언으로만. 대응표 #255 비고 "G3"를 이 처분으로 바꾼다.

## 9. high / G3 / RED→GREEN이 테스트 자체 편집으로 위조된다; baseline "부모 커밋"은 worker가 고르는 값이다

**주장**: 추천안 L25 조건(새 식별자 실패 → 이후 커밋에서 같은 식별자 통과)은 커밋 A `assert False`(RED 관측) → 커밋 B 테스트 본문만 `assert True`로 수정(GREEN)으로 코드 변경 0줄에 충족된다. 기존에 깨져 있던 테스트를 이름만 바꿔도 "새 식별자 실패"다.

**근거**: 추천안 L25; 설계 §9 L288 integrity는 "삭제·skip·assert 약화"만 diff 규칙으로 본다(RED 테스트의 GREEN 시점 동일성 없음); 원장 #102 L148 "red/implement-fix는 관측된 실패 테스트 실행을 요구" — 실행 관측만으로는 위 위조를 못 막는다; 원장 #326 L315 "실행 전 code baseline"은 runner가 잡은 baseline이지 worker 커밋 그래프가 아니다; 원장 L29 "#285 미확인 관찰: pytest가 시작도 못 한 exit 126 실행이 red로 인정될 수 있음".

**대안**: RED fact = `(run, task, sha_red, test_id, blob_of_test_file@sha_red)`. GREEN 인정 조건에 추가: (i) `sha_green`에서 그 테스트 파일 blob(또는 함수 AST)이 `sha_red`와 동일, (ii) `sha_red..sha_green` diff에 non-test 경로 변경 존재. baseline은 부모 커밋이 아니라 task `base_oid`에서의 verify 결과(캐시 1회)에 식별자 부재. `error`(import 실패)는 (i)(ii) 아래에서만 RED로 인정, exit 126/127·ENOENT는 RED 아님(항목 12). RED는 sha에 결속하고 attempt는 provenance만(INV-5는 sha에 관한 것; #3 재진입 무효 규칙을 제어기 관측 sha fact에 적용하면 crash→attempt+1마다 RED를 다시 찍어야 한다).

## 10. medium / G3 / RED verify의 트리거와 sha 선택이 미기술 — 커밋 수만큼 clean checkout verify를 돌리거나 worker 지명이 필요하다

**근거**: 추천안 L25 "worker가 … 커밋을 만들면 제어기가 … verify를 돌려" — 제어기는 collect 때 HEAD만 본다(§8.1 L261). RED→GREEN이 한 attempt 안에서 끝나면 `base_oid..HEAD`의 중간 sha를 찾아야 한다. verify 1회 = 임시 worktree + 전체 테스트(§9 L284).

**대안**: worker가 spool에 `red_candidate: <sha>`를 남긴다(라우팅 힌트, untrusted, §9 L283 용도와 일치). 제어기는 지명 sha에서만 verify. 지명이 없고 composition이 RED를 요구하면 각 새 식별자를 처음 도입한 커밋(`git log --diff-filter=A -S<id>`)에서 verify하되 `policy.max_red_probes`로 상한.

## 11. critical / G4 / `start` 시 leader에서 도구를 해석해 절대 경로를 pin하면 verify가 **leader의 코드**를 검사한다(editable install) — #286 위반이자 INV-5·INV-3′(2) 공동화

**주장**: 설계 §9 verify는 fresh `git worktree add --detach` checkout에서 돈다. 거기엔 `.venv`도 `node_modules`도 없다. 추천안 L28대로 `start` 시 해석한 `<leader>/.venv/bin/pytest`를 pin하면, `uv sync`/`pip install -e`가 만든 editable 설치(`.pth`)가 `<leader>/src/<pkg>`를 가리키므로 임시 checkout에서 `import <pkg>`는 leader 트리를 읽는다. `evidence.verify(tree_hash=sha)`는 sha의 테스트로 leader 코드를 검증한 기록이 된다. 사용자가 leader를 편집하면 verify 결과가 바뀐다(숨은 leader 의존).

**근거**:
- 추천안 L28 "`start` 시 1회 해석해 resolved 절대 경로 + 파일 digest를 `policy.pinned`에 기록".
- 원장 #286 L413 "기본 도구는 **실제 gate checkout**의 `uv.lock` locked 환경 → checkout `.venv` → 선언된 PATH 명령 … leader의 profile 설정 경로와 실행 환경 경로를 분리한다". v1 `tests/test_python_gate_environment.py:33-47`(주석 "Profile declarations may come from the leader, but its environment must not override the checkout being tested"), `:105-130`(`(leader / "uv.lock").touch()  # The leader's environment must not select uv here.`). 대응표 L184는 #286을 **유지**로 둔다 — 추천안은 사실상 변경이다.
- 설계 §9 L284 "임시 clean checkout … worker와 같은 sandbox profile 안에서"; INV-5 L166.
- 파일 digest는 `pytest` 진입 스크립트만 덮는다. site-packages·`.pth`·`node_modules`는 digest 밖 → "pin"이 명목뿐이다. `[추정]` flat 레이아웃은 pytest rootdir 삽입이 editable을 가릴 수 있으나 src 레이아웃(uv 기본)은 leader를 import한다.
- 부수: task가 `uv.lock`을 바꿔 의존성을 추가하면 start 시 env에는 없다 → 그 task는 영원히 verify 실패/unavailable.
- 원장 #14 L132·#131 L170: artifact에 로컬 절대 경로 금지 — `policy.pinned`는 `af export` 아티팩트(§16.1 L404)다.

**대안**: 환경은 **verify checkout 안에서 sha로부터** 만든다. `uv.lock`@sha 존재 → 그 checkout에서 `uv sync --frozen`(uv 실행 파일은 kit.json에 digest pin, `UV_CACHE_DIR` run 범위, `policy.network` 미허용 시 offline). toolchain digest = sha256(`uv.lock`@sha) ⊕ uv digest ⊕ python digest → §9 캐시 키에 이미 있는 자리에 넣는다. `.venv` 계층은 clean checkout에 존재할 수 없으므로 삭제. 선언 PATH 명령 계층은 self-import 검사(프로젝트 패키지 `__file__`이 checkout 아래)를 통과할 때만, 아니면 `gate_unavailable`. kit 도구는 `python -P`(#333 L190). `policy.pinned`에는 digest·상대 경로만.

## 12. medium / G4·G5 / `blocked(toolchain_drift)`는 §9 캐시 키와 중복이고 새 사용자 활동 false block이다; `unavailable`은 exec 이전 실패로 한정해야 하며 셸 exit 126/127을 실패·RED로 세면 안 된다

**근거**: 설계 §9 L284 캐시 키 `(sha, argv, toolchain digest, env allowlist digest, profile digest)` — toolchain이 바뀌면 캐시 miss로 재검증된다. 추천안 L28의 drift 차단은 사용자가 `uv sync`를 다시 돌리기만 해도 run을 멈춘다(v1에는 없던 차단). v1 `tests/test_gate_provenance.py:1197-1206`: unavailable = `exit_code is None`(ENOENT). 원장 L29 #285(exit 126이 red로 인정될 수 있음). 추천안 L31은 "실행 파일 부재·spawn 실패"라고만 쓴다 — gate가 `sh -c`로 돌면 부재는 exit 127로 나타나 "정상 종료 exit≠0"이 된다.

**대안**: toolchain 변화는 `toolchain.observed` fact + 캐시 miss, 차단 없음. gate는 argv exec(셸 없음); unavailable = exec 전 `ENOENT/EACCES/ENOEXEC` 또는 항목 11의 provisioning 실패; exit 126/127은 unavailable로 분류해 실패·RED 어느 쪽에도 넣지 않는다(G3 조건 "정상 종료"에 명시). guard `test_shell_not_found_exit_is_unavailable_not_red`.

## 13. medium / G4 / "kit 실행 파일 vs 프로젝트 도구" 이분법이 git·python·uv·node 같은 host toolchain을 분류하지 못한다

**근거**: 추천안 L28; AGENTS.md "gate·hook 경로에서 sha256이 pin되지 않은 실행 파일(`npx @latest`, PATH 탐색)을 실행하지 않는다"를 문자대로 읽으면 제어기의 `git`도 PATH 탐색이다. 원장 #177 L119(hook 인터프리터는 launcher가 pin), #368 L375(Python pin·launcher digest).

**대안**: 3번째 등급 "host toolchain"을 두고 install 시 launcher가 해석한 경로·digest를 kit.json에 기록(v1 Python pin 방식), 제어기·gate는 그 기록으로만 실행. `test_no_unpinned_executable_in_gate_path`는 세 등급을 열거한다.

## 14. high / G6 / 1단계는 Linux에 provider sandbox가 없어 reviewer를 launch할 수 없다(#406 F1) → 1단계 종료 조건 `verify-done` exit 0이 Linux CI에서 도달 불능; "verifying 정지"안의 기각 사유도 근거가 약하다

**근거**:
- 추천안 L34; 설계 §7.2 L228 "Linux Landlock(v1 #443, 기준 커밋에 없음)", §20 L508 sandbox는 3단계, §16.1 L403 개발·CI는 Linux.
- 원장 #406 L437 "(F1) provider write-sandbox가 없으면 리뷰 phase의 launch 가능 리뷰어는 비고"; v1 `tests/test_practical_run_findings.py:200-223`(`sys.platform="linux"`에서 `launchable == []`). 대응표 L216도 "G6에서 reviewer를 1단계에 넣으면 … capability 거부 guard 포함".
- 설계 §4.1 L131 done ⇐ `review.approved(2+)`. 따라서 1단계 Linux에서 done 불가.
- 기각 사유 "INV 테스트가 done 경로를 덮지 못해": INV-1~6(§4.3)은 done에 특유한 것이 없고, done 경로는 `tests/` 전용 fixture reviewer 프로세스(정상 verdict를 내는 실제 subprocess)로 덮을 수 있다. 원장 #33 L138은 제품 산출물의 stub을 말하지 테스트 fixture를 금지하지 않는다.

**대안**: 둘 중 하나를 명시. (A) reviewer용 read-only Landlock backend를 1단계로 당긴다(§20 표 수정, #443 의존). (B) 1단계 종료 조건을 "Linux: `blocked(review_unavailable)` exit 2가 결정적으로 나온다 / seatbelt 환경: exit 0"으로 쓰고, done 경로 guard는 fixture reviewer로. 현 추천안처럼 둘 다 안 쓰면 1단계 PR이 자기 종료 조건을 못 채운다.

## 15. medium / G6·G11 / reviewer가 읽는 checkout이 미기술이라 live task ws를 읽으면 TOCTOU(INV-5)이고, diff 기준 `base_oid..HEAD`는 worker가 merge 커밋을 섞으면 외부 커밋을 리뷰·통합에 끌어들인다

**근거**: 설계 §9 L287 reviewer subprocess(격리만 언급, 대상 checkout 없음); v1 `tests/test_multi_review_leader_scope.py:24-49`는 reviewer 실행이 leader sweep과 묶여 있음을 보여준다(v1은 bound checkout에서 리뷰). 추천안 L49. 설계 §7.4 L243 `git merge --no-ff` of worker branch; §7.2 L229 "merge … 는 제어기가 integration ws에서만"은 worker가 **자기 브랜치 안에서** `git merge main`을 하는 것을 막지 않는다(sandbox는 자기 ref 디렉터리 쓰기를 허용). 원장 #208 L141의 목적(이미 통합된 커밋 제외)이 pin으로 대체되려면 worker 이력이 선형이어야 한다.

**대안**: reviewer는 verify와 같은 detached 임시 checkout(sha)에서 돌고 `evidence.review.tree_hash = sha`. worker 브랜치는 `base_oid`에서 선형(`git rev-list --merges base_oid..HEAD` 비어 있음, first-parent)이어야 하며 아니면 `task.failed(history_not_linear)`(attempt 소비). 그러면 `base_oid..HEAD`·`integration_base_oid..int HEAD`가 잘 정의된다. guard `test_worker_branch_with_merge_commits_is_not_integrated`.

## 16. medium / G7 / `next_command = af status`만 두면 status 축 drift의 ack 입구가 사라지고(#169 "해제 방법 없으면 탈출구 0"), `approval_command = next_command + ' --approve'` 합성이 깨진다

**근거**: 추천안 L37; 설계 §5 L182 "`approval_command = next_command + ' --approve <token>'` … token은 (run, step attempt, 표시 artifact digest)에 결속"; v1 `tests/test_runner_smoke.py:662-695`(`ACCEPT_LEADER_DRIFT_FLAG in str(blocked.value)` — "차단 메시지가 해제 방법을 들고 있어야 한다. 없으면 탈출구가 0이다"); 원장 #80 L190(안내 명령은 read-only), #18(대응표 L238: 진입 지침은 `next_command` 기준) — `status`를 따라가면 영원히 status만 돈다.

**대안**: drift/blocked의 `next_command = af status --worktree <int>`(read-only, #80·#73 L42 충족). status 축 drift에만 `approval_command = af continue --approve <token>`을 내고 token을 (run, 관측 seq, drift 보고 digest)에 결속 → §5의 기존 결속 장치로 #169 "보고된 상태에만"을 구현. HEAD 축·`run_commits`는 `approval_command` 없음. "`status` 쓰기 0"은 ledger·run-state 기준이고 tripwire stamp cache(#167 L101) 쓰기는 state root 아래에서 허용함을 명시(#218 L72 "무효 대상 생성 금지"와 구분).

## 17. low / G8 / pin에 선택 입력이 없으면 #236의 "명시·auto·unknown env fallback·malformed 진단 구분"이 감사에서 사라진다

**근거**: 추천안 L40; 원장 #236 L217; 설계 §10.1 L318 `bundle.pinned`는 digest만.

**대안**: `bundle.pinned.profile = {digest, selected_by: env|explicit|auto, env_value|null, fallback_reason|null}`. malformed는 `start` 실패(rc≠0, run 미생성 — #81 L90 "실패 시 binding·active 표식 잔류 금지").

## 18. low / G9 / bare `af`를 lifecycle 인식 이름에 더하면 이름 충돌 표면이 두 배가 된다

**근거**: 추천안 L43; 원장 #372 L396 "lifecycle 인식은 launcher가 `${0%/*}/../..`로 고르는 root가 leader일 때만"(설치 launcher 쪽은 root 검증이 있지만 bare 이름은 이름뿐). `af`는 짧아 다른 도구와 겹칠 수 있다.

**대안**: `af`는 설치 launcher 파일(`<leader>/.agent-flow/bin/af`, MANAGED·digest)로 두고 argv[0] 인식은 그 경로에 적용. bare `af`의 lifecycle 면제는 `test_lifecycle_exemption_stays_narrow`에 명시적으로 열거(네 명령 그대로, 이름만 추가)하고 충돌 위험을 §6에 적는다.

## 19. low / G10 / 결함 없음 — 단 #329의 `python-minimum` job이 required여야 한다

**근거**: 원장 #329 L318 "required `pytest` check는 이 `python-minimum` job도 성공해야 통과". 추천안 L46은 matrix만 말한다. §16.1에 required 명시.

## 20. low / G15 / 결함 없음 — digest 대상이 원문 바이트임을 명시

**근거**: 추천안 L52; 원장 #300 L252(파일·줄·키 오류). `bundle.pinned` profile digest는 파싱 결과가 아니라 파일 바이트여야 중복 키 거부가 pin 뒤에도 재현된다.

## 21. medium / G17 / 1단계 worker의 위치와 integration 브랜치의 쓰기 주체가 단계마다 다른데 추천안은 표만 고친다

**근거**: 추천안 L55; 설계 §20 L506(1단계: v1 claim을 integration ws에), §7.2 L229 "merge·branch -D·update-ref는 제어기가 integration ws에서만", §7.1 L221 "PR 소스 브랜치". 1단계에는 task ws가 없으므로 worker는 integration ws에서 돌고 int 브랜치에 직접 커밋한다 — 3단계의 "int는 제어기만 쓴다" 신뢰 모델과 다르다. 1단계에서 쓴 guard(`int 브랜치 쓰기는 제어기만`)는 1단계 fixture에서 거짓이다.

**대안**: §20에 "1단계: worker = integration ws(bound, v1 claim), int 브랜치 worker-writable, verify는 int HEAD sha; 3단계: int 브랜치 제어기 전용, worker는 `af/<run>/<task>/`"를 적고 guard 이름에 단계를 붙인다. 항목 3·5(sandbox 없는 1단계의 메타데이터·tripwire 처리)는 이 배치의 직접 결과다.

---

## G별 판정

| G | 판정 | 조건 |
|---|---|---|
| G2 | **수정 후 채택** | L16 "worker 턴 중 귀속" 삭제(항목 1); 보호 집합·관측 축 열거, `refs/` 전체 digest 철회(2); 4번째 필요조건 `run_commits`(1); replace/commit-graph/alternates 차단 + 제어기 git env(3); INV-3′(2) 문구 정정·`.agent-flow/` 제외(4); 1단계 tripwire 결과를 attempt 비소비 fact로(5); ack 권한 주체(6). 강제 모드 비차단(7)은 선택이되 비용 명시 필수 |
| G3 | **수정 후 채택** | CI 유예는 1단계 미지원으로 명시, behavior-preserving 자기 선언 금지(8); RED 테스트 불변·non-test 변경·`base_oid` baseline·126/127 제외(9, 12); 트리거·sha 지명(10) |
| G4 | **기각(현 문안) → 재작성** | start 시 leader 해석·절대 경로 pin 철회, verify checkout 내 sha 기반 provisioning(11); `toolchain_drift` 차단 철회(12); host toolchain 등급(13) |
| G5 | **수정 후 채택** | unavailable = exec 전 실패·provisioning 실패, 126/127 분류(12) |
| G6 | **수정 후 채택** | Linux sandbox 의존을 §20에 명시(A 또는 B)(14); reviewer checkout = detached sha(15) |
| G7 | **수정 후 채택** | status 축 ack용 `approval_command` 결속, HEAD 축 없음, `status` 쓰기 0의 범위(16) |
| G8 | **채택** | 선택 입력 기록(17) |
| G9 | **채택** | 충돌 위험 명시(18) |
| G10 | **채택** | required job 명시(19) |
| G11 | **수정 후 채택** | worker 이력 선형 조건·리뷰 checkout(15) |
| G15 | **채택** | 원문 바이트 digest(20) |
| G17 | **수정 후 채택** | 1단계 worker 배치·int 브랜치 쓰기 주체 명시(21) |


## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/stage1-gaps-recommendation.md (설계 공백 G2–G11·G15·G17 처분 추천안).
근거: docs/design/agent-flow-v2-design.md (정본, 특히 §4–§9·§13·§18.2·§20), docs/regression-ledger/v2-mapping.md, references/v1@b421c977/regression-ledger/ledger.md·guards-index.md·tests/, references/v1@b421c977/AGENTS.md, /home/user/agentFlow/AGENTS.md.

공격할 것:
1. 각 추천이 회귀 원장 계약을 위반하거나 새 구멍을 여는가(특히 G2 INV-3′: worker가 leader 변화를 사용자 ff로 위장하는 경로, 사용자 동시 활동 오탐, 3조건 판정의 우회, reflog 위조, run이 leader에 실제로 의존하는 숨은 지점).
2. AGENTS.md "하지 않을 것"(사전 차단 3번째 규칙, lifecycle 면제 확장, 자기 신고 증거, 미pin 실행 등)과 충돌하는가.
3. INV-1(next는 ledger·policy만 읽음)·INV-2 결정성과 충돌하는가(G4 toolchain drift, G3 RED 관측 등).
4. 더 단순하거나 더 안전한 대안이 있는가. 있으면 구체적으로.
5. 추천이 빠뜨린 차단 공백.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / G번호 / 주장 / 근거(파일:줄 인용) / 대안`. 추정은 `[추정]`. 마지막에 G별 판정 표(채택 / 수정 후 채택 / 기각). 근거 없는 일반론 금지.
```
