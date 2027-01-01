# 1단계 결정 D1–D5(r1) 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/stage1-gaps-recommendation.md` r1 "결정 필요". 처분은 r2 끝의 리뷰 C·D 처분표.

# 적대적 리뷰 — `stage1-gaps-recommendation.md` r1 "결정 필요" D1–D5 (Fable 5.1)

대상: `docs/design/proposals/stage1-gaps-recommendation.md` r1의 D1–D5(L168-172)와 각 결정이 기대는 본문(G2·G3·G4·G6·G7·G19·G20). 저장소 파일은 읽기만 했다. 줄 번호는 현재 파일 기준. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

약어: 추천안 = `docs/design/proposals/stage1-gaps-recommendation.md`, 설계 = `docs/design/agent-flow-v2-design.md`, 원장 = `references/v1@b421c977/regression-ledger/ledger.md`, 대응표 = `docs/regression-ledger/v2-mapping.md`, v1 tests = `references/v1@b421c977/tests/`, AGENTS = `AGENTS.md`.

**이 컨테이너에서 실측한 환경 사실**(추천안·AGENTS L34와 대조용):
- `git version 2.43.0`(Ubuntu 24.04 apt `1:2.43.0-1ubuntu7.4`) — AGENTS L34 "git ≥ 2.45" 불충족. `python3` 기본 3.13.17(`/usr/bin/python3.11`·`3.12`·`3.13` 모두 존재) — AGENTS L34 "Python 3.12"·추천안 L119 "개발 컨테이너 3.12" 불일치. `uv 0.11.32`, node 22, `claude`·`codex` CLI는 `/opt/node22/bin`에 있음.
- Landlock: `CONFIG_SECURITY_LANDLOCK=y`, `CONFIG_LSM`에 landlock 포함, `landlock_create_ruleset(NULL,0,VERSION)` = **ABI 7**. `unshare -r`·`unshare -rm` 성공. uid 0.
- 전역 git config에 `commit.gpgsign=true`, `gpg.ssh.program=/tmp/code-sign` — 제어기의 커밋·merge가 pin되지 않은 외부 실행 파일을 부르는 환경이 실재한다.
- scratchpad에서 git 2.43으로 실행한 실험(저장소 밖): ① `git replace` 뒤 `git worktree add --detach <good>`가 evil 트리를 꺼내고 `GIT_NO_REPLACE_OBJECTS=1`이 이를 막음(추천안 G19 L150 유효). ② `GIT_CONFIG_GLOBAL`의 `filter.x.smudge` + 트리 안 `.gitattributes`로 `-c core.hooksPath=/dev/null`인 checkout의 파일 내용이 blob과 달라짐(아래 #2). ③ `GIT_GRAFT_FILE=/dev/null`이 2.43에서 유효. ④ `git pack-refs --all` 뒤 `git branch -D <run ref>`가 `packed-refs`를 다시 씀(아래 #5). ⑤ `gc.writeCommitGraph` 기본 true, `git gc`가 `objects/info/`에 씀.

---

## D4 — G3 CI 유예

### 1. critical / D4 / 추천 (i)은 **배포 python profile로는 `start` 자체가 불가능**하고, 기각안 (ii)도 첫 verify에서 같은 결과다. 결정표가 이 비용을 적지 않았다

**주장**: (i) "profile의 필수 gate가 `execution: ci`면 `start`가 rc 2 `ci_gate_unsupported`로 거부"(추천안 L51·L171)는 v1이 배포하는 `python.yaml`의 `test` gate(`required: true` + `execution: ci` + `ci_check: pytest`)에 그대로 걸린다. 즉 1단계 v2는 Python 프로젝트(agentFlow 저장소 자신 포함)에서 한 번도 시작하지 못한다. (ii) "verify 시점 `gate_unavailable` 흡수"도 필수 gate unavailable → `blocked(gate_unavailable)`(G5 L73)이므로 첫 `continue`에서 멈춘다. 두 옵션 모두 "Python = 1단계 미지원"인데 트레이드오프 칸(L171)은 "조기·결정적" vs "늦게 막힘"만 비교한다.

**근거**: `references/v1@b421c977/profiles/python.yaml:25-29`(`- id: test / command: ["pytest","-q"] / required: true / execution: ci / ci_check: pytest`); `profiles/_schema.yaml:98-103`(`execution: "local | ci (default: local)"`, `ci_check` 필수); 배포 profile 13개 중 `execution: ci`+`required: true`는 python 하나(전수 확인). 설계 §20 L506 "제품에서는 v1 runner와 병행" — 병행 대상의 기본 profile이 막힌다. 원장 #255 L168의 계약은 "유예는 … 에만"(유예 **제한**)이지 "ci gate가 있으면 run 거부"가 아니다. v1에서 `execution: ci` gate는 로컬 gate 실행에서 빠질 뿐 run을 막지 않는다(`tests/test_test_evidence_gate.py:334-347`).

**대안 (iii)**: 1단계는 **유예 경로를 두지 않고** `execution: ci`인 필수 gate를 verify checkout에서 선언된 `command`로 **로컬 실행**한다(명령은 profile에 이미 있다). `ci_check` 상관은 6단계 `ci_watch`로. 효과: #255는 "유지"(유예가 없으므로 유예 조건은 공허하게 참, RED-first·로컬 gate 유지) — 추천안 L176의 "#255 유지→변경" 자체가 불필요해진다. 로컬 실행이 정말 불가능한 gate는 `gate_unavailable`(G5)로 **그 run에서** 드러나지 `start` 거부가 아니다. guard: `test_ci_only_required_gate_runs_locally_in_stage1_and_is_never_deferred`, `test_shipped_python_profile_starts_in_stage1`. 선택 ci gate 무영향(#382)은 그대로.

### 2. medium / D4 / `kind=new` RED의 전제 `profile test_paths`는 v1 profile 스키마에 없는 **새 키**이고 배포 profile 어느 것도 선언하지 않는다 — 결정 없이 승인하면 `test_first` node는 어떤 profile에서도 `produces`를 못 채운다

**근거**: 추천안 L47 "`git diff base_oid..sha_red`가 profile `test_paths` 안에만 있음"; `profiles/_schema.yaml` 전체에 test 경로 키 없음(`test_path|tests/|test_glob|test_dirs` grep 0건, `test` 언급은 L98 gate id 예시뿐); #300·G15(L135)는 스키마 밖 키를 거부하므로 선언 없는 키는 쓸 수 없다. **대안**: D4에 "profile 스키마에 `test_paths[]`(1단계, #300 거부 규칙 적용) 신설 + 배포 profile 전부에 기본값 선언, 미선언 profile은 `test_first` 요구 composition에서 `start` 거부(진단에 키 이름)"를 명시 결정으로 추가.

---

## D1 — INV-3′ / AGENTS.md 문구

### 3. high / D1 / G19가 닫는 메타데이터 집합에 **git config가 지정하는 실행 파일 경로**(smudge/clean filter, merge driver, gpg 프로그램, `include.path` 대상, 전역·시스템 config)가 빠져 있어, 1단계(worker sandbox 없음)에서 제어기 verify checkout이 다른 내용을 꺼내고 임의 명령을 제어기 권한으로 실행한다 — INV-5 공동화

**공격**: 1단계 worker(= bound host 세션, 추천안 L141)가 `git config --global 'filter.x.smudge' '<cmd>'`를 쓴다(HOME의 `.gitconfig`는 v1 사전 차단의 보호 리터럴 — leader·형제 checkout·runtime state — 가 아니고(v1 AGENTS L38), #197의 host 설정 디렉터리 거부는 provider sandbox 아래에서만 작동한다(원장 L108, 1단계 worker는 sandbox 없음)). int 브랜치에 `.gitattributes`(`*.py filter=x`)를 커밋한다. 제어기가 `-c core.hooksPath=/dev/null`로 `git worktree add --detach <sha>`를 돌리면 `<cmd>`가 제어기 uid로 파일마다 실행되고 working tree 내용이 blob과 달라진다. `rev-parse HEAD^{tree}`는 그대로이므로 `evidence.verify(tree_hash=sha)`는 다른 내용을 검증한 기록이 된다. **실측(git 2.43, scratchpad)**: `GIT_CONFIG_GLOBAL`에 filter 정의 + 트리 안 `.gitattributes` → checkout된 `app.py`에 smudge 출력이 섞임, `HEAD^{tree}` 불변, `git status`는 `clean filter 'x' failed`. 같은 통로로 `merge.<d>.driver`(3단계 제어기 `git merge --no-ff`, 설계 L243), `gpg.program`/`gpg.ssh.program`(이 컨테이너 전역 config가 실제로 `commit.gpgsign=true`·`gpg.ssh.program=/tmp/code-sign`), `diff.<d>.textconv`가 열린다.

**근거**: 추천안 G19 L150 env 목록은 `GIT_NO_REPLACE_OBJECTS`·`core.commitGraph`·`GIT_GRAFT_FILE`뿐; L151-152 digest 집합은 `refs/replace/`·`alternates`·`grafts`·`shallow`뿐이고 G2(3) L32 보안 digest는 `config·hooks/·info/`까지 — **repo `config`는 pin되지만 전역·시스템 config와 `include.path` 대상은 어디에도 없다**. 설계 §7.2 L230 env도 hooksPath·fsmonitor·OPTIONAL_LOCKS·locale뿐. AGENTS L23 "gate·hook 경로에서 pin되지 않은 실행 파일 실행 금지"를 제어기 git이 어긴다. 원장에 해당 항목 없음(신규).

**대안**: 제어기의 모든 git 호출 env에 `GIT_CONFIG_GLOBAL=<runtime root의 제어기 소유 config>`·`GIT_CONFIG_NOSYSTEM=1`·`-c commit.gpgsign=false -c tag.gpgsign=false`·`-c user.name/email=<agent-flow identity>` 추가(G19 L150 목록 확장). repo `config` digest pin은 유지하되 `include`/`includeIf` 섹션이 있으면 `start`가 그 대상 파일도 digest에 넣는다. verify는 §9 조건 (3) "전후 tree hash 동일"과 같은 형태로 **보안 digest를 verify 전후 양쪽에서 찍어** 다르면 verify 무효(같은 `continue` 안에서 worker가 config를 바꾸는 race 차단). guard: `test_tracked_gitattributes_filter_cannot_change_the_verified_checkout`, `test_controller_git_ignores_global_and_system_config`, `test_security_digest_is_bracketed_around_verify`.

### 4. medium / D1 / 조건 (c) "`<common>/logs/HEAD` **마지막 항목**이 이 이동"은 관측 간격이 긴 v2에서 정상 사용자 활동을 `unrecorded`(승인 불가)로 만든다 — 문구가 두 해석을 허용하고 하나는 #89 회귀다

**주장**: v2 관측은 `continue`/`status` 시점뿐이다(추천안 L29·설계 L162). 두 관측 사이에 사용자가 pull → commit → pull(모두 같은 브랜치 ff)을 하면 reflog 마지막 항목은 `mid→new`이지 `old→new`가 아니다. (c)를 "마지막 항목의 from==old ∧ to==new"로 구현하면 `blocked(leader_head_drift, kind=unrecorded)`·approval_command 없음(L30) → 출구는 사용자가 leader를 `old`로 되돌리거나(자기 커밋·pull 유실) `abort`. v1 snapshot도 bind 시점 고정이고(`tests/test_host_write_boundary.py:236-305`: 재기록해도 `leader_snapshot` 보존) 필드는 `head·branch·status·scope`뿐(`tests/test_multi_review_leader_scope.py:45-50`, reflog 커서 없음)이므로 v1은 체인을 받아들이는 구현이어야 하는데 `[추정]`(소스 미포함), 추천안 문구는 그보다 좁다.

**근거**: 추천안 L30 "(c) leader 자신의 reflog(`<common>/logs/HEAD` 마지막 항목)가 이 이동"; v1 guard `test_head_moved_without_the_leader_recording_it_is_blocked`(`:2135-2160`)는 **1회 ff 뒤 마지막 줄 삭제**만 본다 — 다중 hop을 단정하는 guard가 없다. 원장 #89 L87 "pull 같은 정상적인 leader 변화로 워커가 멈추면 안 된다".

**대안**: (c)를 "reflog에 `old`에서 `new`까지 leader 자신이 기록한 항목의 연속 체인이 있고, 각 hop이 (a)(b)를 만족"으로 쓴다. 추가로 `core.logAllRefUpdates=false`인 leader는 모든 ff가 unrecorded가 되므로 `start`가 진단과 함께 거부(G19의 `shallow` 거부와 같은 자리). guard: `test_two_leader_pulls_between_observations_are_one_recorded_advance`.

### 5. medium / D1 / INV-3′(1)의 "무쓰기" 집합은 v2 프로세스의 **정상 git 동작**으로 깨진다(`packed-refs`·`objects/info/**`·`logs/**`) — AGENTS.md에 올리면 반증 가능한 불변식이 된다

**근거(실측)**: 사용자가 `git gc`/`pack-refs`를 한 뒤 제어기 정리(§7.5 L248 run ref 삭제)가 `git branch -D refs/heads/af/<run>/…`를 하면 `packed-refs`가 다시 써진다(scratchpad 실험 ④). `gc.writeCommitGraph` 기본 true(실험 ⑤), `gc.auto` 기본 6700 — 제어기의 `git worktree add`·`merge`·worker 커밋이 auto-gc를 유발하면 `objects/info/commit-graph`·`objects/info/packs`를 쓰고 `reflog expire`로 `logs/**`를 고쳐 쓴다. 설계 §7.3 L237은 `gc.auto=0`을 **worker env에만** 고정하고 §7.2 L230 제어기 env·추천안 G19 L150에는 없다. 추천안 L20은 `packed-refs`·`objects/info/**`·`logs/**`를 무쓰기 집합에 넣고 L38 guard(N=16, 보호 집합 digest 전후 동일)는 fixture에서만 참이다.

**대안**: 제어기 env에 `-c gc.auto=0 -c gc.autoDetach=false -c maintenance.auto=false` 추가. `packed-refs`는 무쓰기 집합에서 빼고 관측 축으로 옮긴다("run ref가 아닌 항목 불변"). AGENTS 문안의 보호 집합 열거에서 `packed-refs`를 제외하거나 "다른 ref 항목"으로 쓴다.

### 6. medium / D1·D3 / status 축 ack가 ledger fact만 남기면 1단계 v1 tripwire(hook)는 **bind 시점 snapshot**을 계속 비교하므로 ack 뒤에도 worker의 모든 명령이 exit 2를 받는다 — run은 풀렸는데 worker는 갇힌다

**근거**: `hooks/worktree-tripwire.py:68-84`는 `binding.leader_snapshot`과 비교해 exit 2; v1 테스트는 lifecycle 명령의 재기록이 `leader_snapshot`을 **보존**함을 단정(`tests/test_host_write_boundary.py:274,305`). 추천안 L31 ack = `approval.leader_drift_ack{…}` + token, L34 "tripwire exit 2는 라우팅 힌트" — binding snapshot 재캡처가 어디에도 없다. v1이 ack 뒤 어떻게 tripwire를 멈췄는지는 소스 미포함 `[추정]`(runner meta `leader_drift_acknowledgements`만 확인, `tests/test_runner_smoke.py:684-695`). **대안**: ack 처리에 "v1 형식 binding의 `leader_snapshot`을 보고된 상태로 재캡처(또는 hook이 ack 레코드를 읽어 재기준선 적용)"를 명시, guard `test_ack_recaptures_the_snapshot_the_stage1_tripwire_reads`.

### 7. medium / D1 / 조건 (d) `run_commits`는 "worker 코드가 사용자 ff로 위장하는 경로를 기계적으로 닫는다"(L30)고 쓰였지만 실제로는 `merge --ff-only <run ref>` **한 형태**만 막고, 같은 worker가 `cherry-pick`·`commit-tree`로 새 sha를 만들면 (a)–(d)를 모두 통과한다. 보안 가치는 0에 가깝고, 대신 승인 불가·abort 전용 차단 1종을 사용자 흐름에 더한다

**근거**: 추천안 L35 스스로 "leader에서 직접 commit/cherry-pick은 (a)–(d)를 통과"를 인정; L30 비용 "사용자가 DONE 전에 int 브랜치를 main에 직접 merge하고 pull하면 `run_commits`로 막힌다 … 출구는 abort". (d)의 실제 효과는 "실수로 int를 main에 ff한 경우"의 탐지뿐이다(적대적 worker에는 무효). AGENTS 문안(L168)이 "#165 3조건 + run_commits 필요조건으로 분류"를 불변식으로 올리면 거짓 보안 속성이 정본이 된다. (이 조건은 이전 리뷰 B1에서 내가 제안한 것이다 — 그때의 "기계적으로 닫는다"는 과장이었다.)

**대안**: (d)는 유지하되 설명을 "실수 경로 탐지(적대적 경로는 3단계 sandbox의 reflog·index·working tree 거부가 닫음)"로 바꾸고, `status` 출력에 old/new OID와 발견된 run 커밋 목록을 넣어 abort 외 출구(leader `reset --hard old`)를 사용자가 실행 가능하게 한다. AGENTS 문안에서는 "run_commits"를 빼고 "#165 3조건으로 분류, HEAD 축 승인 불가"만 둔다.

### 8. low / D1 / ack의 worker 거부(L31 "attempt token이 env에 있는 프로세스 거부")는 `env -u`로 벗겨지고, 1단계 worker = host 세션은 `status`(lifecycle 면제)로 `approval_command`를 본다 — v1과 같은 자기 승인 가능성이 남는데 문구는 "거부"로 읽힌다

**근거**: v1 `tests/test_runner_smoke.py:855-863`(worker 세션이 `continue --accept-leader-drift` 호출 가능); 설계 §13 L363 `actor.kind`·`authorized_by`는 자기 신고; 추천안 L141 1단계 worker = int ws bound 세션(task ws 없음 → "task ws 호출 거부"는 적용 대상 없음). **대안**: "env 토큰 거부는 best-effort; 감사 근거는 `authorized_by` 출처(transcript 위치·harness approval id, §17 L424 `drive`)"로 쓰고 보안 속성으로 적지 않는다.

### 9. low / D1 / AGENTS.md 개정 문안(L168)의 모순·해석 여지

- "보호 집합(working tree·index·HEAD·**브랜치 ref**·reflog·config·hooks)" — 예외(`refs/heads/af/<run>/**`·`int-<run>`, 추천안 L21; 1단계 int 브랜치는 worker-writable, L141)가 없어 문자대로면 1단계 worker 커밋과 제어기 ref 생성이 모두 위반이다.
- "Decision 입력은 pin된 OID와 ledger뿐" — INV-1(AGENTS L11)은 "ledger와 policy"다. pin된 OID는 ledger(`run.created`) 안에 있으므로 중복이고 policy가 빠진다.
- "`.agent-flow/` 런타임 경로 제외" — 설치본(`hooks/`·`bin/`·`runtime/`·`kit.json`)도 `.agent-flow/` 아래다(설계 §13 L359). 제외 대상은 `runs/`·spool·`skills-read.jsonl`·stamp cache(추천안 L19)로 열거해야 install 차단(§15 L390)·#100과 충돌하지 않는다.
- "HEAD 축은 승인 불가" — 보안 digest 축(L32)도 승인 불가, status 축만 승인 가능. 세 축을 적어야 한다.
- 추천안 L3의 AGENTS 수정 범위(INV-3·L23·L29)에 **L21**이 없다. L21은 아직 `abort`/`reconcile`을 lifecycle 면제로 적고 있는데 `reconcile`은 삭제된 동사(설계 §23 L572, §18.2 G1 "AGENTS.md 면제 목록의 reconcile도 정정 대상")이고 `abort`는 면제가 아니라 launcher 특권(원장 #371·#372, v1 `_LIFECYCLE_COMMANDS` = {continue, run, start, status}, `tests/test_host_write_boundary.py:2295-2297`). G9 guard가 동사 4개를 고정하는데 AGENTS는 6개를 말한다.
- 추천안이 손대지 않는 **L34**는 실측과 다르다(git 2.43, Python 3.13 기본). 추천안 어디에도 git ≥2.45가 필요한 기능이 없다(`GIT_NO_REPLACE_OBJECTS`·`GIT_GRAFT_FILE`·`core.commitGraph`·`--is-ancestor`·`rev-list --merges`·`worktree add --detach` 모두 2.43에서 실측 동작; reftable은 **거부** 대상이라 지원 버전이 필요 없음). 하한을 2.43(24.04 LTS apt)으로 내리고 근거 기능을 적거나, setup script의 git 출처를 적어야 한다.

---

## D2 — G6 1단계 범위(Landlock)

### 10. high / D2 / 추천 A의 근거 "Linux CI에서 **실제** 2+ reviewer로 done 도달"은 §16.1·§20과 충돌한다 — 자동 CI는 모델을 호출하지 않으므로 done 경로 guard는 어차피 fixture reviewer이고, A와 B의 실제 차이는 backend 유무뿐이다

**근거**: 설계 §16.1 L407 "하네스 smoke … 모델 호출이 있으므로 수동 트리거"; §20 L506 1단계 종료 조건 "INV 테스트, guard 이관"(실제 done 요구 없음); §16 L399의 "exit 0=done"은 제품 CI 사용법이지 이 저장소의 CI gate가 아니다. 추천안 L169 "A … Linux CI에서 실제 2+ reviewer로 done 도달"·L85 "B는 제품 reviewer launch를 증명 못 함(A11)" — A도 자동 CI에서는 증명 못 한다(`claude`·`codex` + 키 + 비용). 원장 #33 L138은 **제품** stub 산출물 금지이지 테스트 fixture 금지가 아니다(이전 리뷰 B14와 동일).

**대안**: D2를 "A′ = Landlock reviewer/verify profile 2종을 1단계에 + 자동 CI의 done 경로는 **실제 Landlock 아래에서 fixture reviewer 실행 파일**(정상 verdict를 내는 subprocess)로 + 실제 provider done은 수동 smoke job"으로 쓴다. B의 "종료 조건 문구를 반드시 고친다"는 A′에서도 필요하다(§20 1단계 종료 조건에 "Linux: Landlock backend로 done 도달(fixture reviewer)" 명기).

### 11. medium / D2 / "쓰기 거부 목록 형태라 Landlock으로 표현 가능 `[추정]`"(L83)은 메커니즘이 반대다 — Landlock은 **allow-list**이고 허용 디렉터리 안의 하위 경로를 거부할 수 없다. 두 profile이 성립하는 조건을 명시해야 구현자가 #314를 잘못 옮기지 않는다

**근거**: Landlock 규칙은 경로(inode)에 권한을 **부여**만 하며 조상 디렉터리가 허용하면 하위는 거부 불가(커널 문서; 이 컨테이너 ABI 7). 따라서 verify profile("임시 checkout 안 쓰기 허용") 안에서 "#314 `<checkout>/.agent-flow` 거부"는 표현 불가 — 성립 조건은 **verify checkout에 `.agent-flow/`가 없을 것**(clean `worktree add --detach`, §7.1 L222의 kit copy·machine config carry를 verify checkout에는 적용하지 않음)이다. reviewer profile(checkout read-only)에서는 공집합이라 자동 성립. #321(symlink 이름·target)은 Landlock이 inode 기준이라 자연 충족, #197(host 설정 디렉터리)은 HOME 전체 비허용 + provider state home을 run scratch로(v1 관행 `tests/test_isolation_fail_closed.py:875-877`)로 충족. **대안**: L83을 "Landlock allow-list: reviewer = `/` read + scratch/state-home write; verify = 위 + 임시 checkout + run 캐시 write; verify checkout에는 kit 자산을 복사하지 않는다"로 고치고 guard `test_verify_checkout_contains_no_kit_assets`.

**실현 가능성(실측)**: 이 컨테이너 Landlock ABI 7, `unshare -r/-rm` 가능, uid 0에서도 Landlock 적용. GitHub `ubuntu-24.04` runner는 kernel 6.8 → ABI 4 `[추정]`(fs 규칙 충분). Python 표준 라이브러리에 바인딩이 없어 ctypes syscall 444–446 + `prctl(PR_SET_NO_NEW_PRIVS)`를 launcher/`preexec_fn`에서 호출해야 한다. v1 #443(Landlock reviewer backend)은 **merged이지만 기준 커밋 밖**(`pull-requests.md:30` "기준 포함: 아니오", `issues.md:18` #422 OPEN)이고 AGENTS는 v1 코드 복사를 금지하므로 계약 테스트(`test_isolation_fail_closed.py:518-660`의 의미)에서 새로 쓴다. 범위 증가는 사실이나 "실측 미검증"(L169)은 이제 부분 해소.

### 12. medium / D2·D5 / verify sandbox + G4(iii) `uv sync --frozen`이 함께 성립하려면 env·허용 경로가 더 필요하고 `policy.network` 기본값이 미정이다

**근거**: 추천안 L63은 `UV_CACHE_DIR`(run 범위)·`--offline`만 적는다. uv는 `requires-python`에 맞는 인터프리터가 없으면 **다운로드**해 `~/.local/share/uv/python`에 쓴다 → sandbox 거부로 `gate_unavailable`이거나, 허용하면 (ii) python pin과 다른 인터프리터로 돌아 "toolchain digest = … ⊕ python digest"가 거짓이 된다. `UV_PYTHON=<(ii) pin>`·`UV_PYTHON_DOWNLOADS=never`·`UV_PYTHON_INSTALL_DIR`(run 범위)·`TMPDIR`(scratch)이 필요하다. 프로젝트 테스트가 `git`을 부르면 `<common>/worktrees/<verify>/index.lock` 쓰기가 필요한데 verify profile 허용 경로에 없다(→ `GIT_OPTIONAL_LOCKS=0`을 verify env에도). `policy.network`(설계 §13 L362 `inherit|deny`)의 기본값이 없고, `deny`+빈 캐시(CI 새 컨테이너)면 `uv sync --offline`은 항상 실패 → 매 run `gate_unavailable`. **대안**: D2/D5에 "1단계 verify provisioning의 network 기본 `inherit`, uv env 4종, verify env `GIT_OPTIONAL_LOCKS=0`"을 명시.

---

## D3 — 강제 모드 status 축

### 13. medium / D3 / (i)는 1단계에서 옳지만, 결정표가 두 가지를 빠뜨렸다: ① 이 결정은 1단계 결정이 아니라 3단계 결정이다(강제 fact 자체가 3단계에만 존재), ② CI principal에서는 status 축 차단의 출구가 **없다**

**근거**: (ii)의 전제 `require_write_enforcement`가 fact로 충족된 run은 설계 §7.2 L228·§20 L508(sandbox는 3단계)대로 1단계에 존재하지 않으므로 1단계 (i)/(ii) 선택은 공허하다 — 사용자가 "(i) 승인"을 영구 결정으로 오해하지 않게 "3단계 착수 시 재결정"으로 표기해야 한다. ② 설계 §16.1 L404 "클라우드에는 사용자 leader가 없다. CI checkout이 leader 역할"; §16 L399 CI는 `--no-approval`; 추천안 L170 (i) "모든 모드". CI job의 다른 step(캐시 복원·`setup-*`·lint 자동 수정)이 checkout을 건드리면 `blocked(leader_status_drift)` + approval_command인데 승인할 사람이 없다 → exit 2 종료. v1 `tracked-only`(`_schema.yaml:56-68`)도 ignored만 좁힌다. **대안**: D3에 "CI principal(`--no-approval`)에서는 status 축 drift를 `leader.changed` 감사 fact로만 기록하고 차단하지 않는다(사용자 leader가 없으므로 #169 ack 경로의 보호 대상이 없음), 또는 CI 전제에 '`start` 뒤 checkout 무변경'을 추가"를 1줄로 결정.

### 14. low / D3 / 비용 문구 "ack마다 run이 멈춘다"는 수렴 불가 사례를 숨긴다

**근거**: v1 `_schema.yaml:56-68` 실측(Android leader ignored 8,395개 중 `build/` 8,038, ack가 보고 상태에만 붙어 daemon이 쓰는 동안 수렴하지 않음). v2 run은 수 시간이므로 `leader_tripwire` 기본 `all`이면 더 자주 일어난다. **대안**: `start`가 leader ignored 경로 수를 세어 임계 초과 시 `tracked-only` 선언을 권고하는 배너(원장 #170 유지, 기본값 불변).

---

## D5 — AGENTS.md L23·L29

### 15. high / D5 / L23 개정 문안의 3등급 분류에 **provider CLI(`claude`·`codex`)** 가 없다. (ii)로 넣으면 CLI 자동 업데이트 1회로 run이 abort 전용 차단에 빠지고, 안 넣으면 `done`을 결정하는 실행 파일이 pin 없는 PATH 탐색으로 남는다

**근거**: v1 reviewer launch는 bare 이름 PATH 탐색(`tests/test_reviewer_launch_policy.py:24-26` `CliInfo("claude", ("claude",), ("-p",))`, `cli_by_name`), 버전은 관측 기록만(`_cli_version`). 추천안 L61-63 등급은 kit 소유 / host toolchain(git·python·uv·node) / 프로젝트 도구. L62 "(ii) 불일치는 hook integrity 위반 또는 `gate_unavailable`" + 설계 §15 L390 "install은 활성 run이 있으면 차단"(re-pin 불가) → 수 시간 run 중 `claude` 자동 업데이트(또는 `apt upgrade git`, `brew upgrade node`)가 일어나면 유일한 출구는 `abort`다. v1은 launcher **Python만** digest pin(`tests/test_hook_integrity.py:553-575,586-597`, `tests/test_cli.py:2169`)이고 git/node/uv는 PATH다 — (ii)의 digest 확장은 v1에 없던 차단이며 B12·추천안 L64가 프로젝트 도구에 대해 철회한 것과 같은 종류다. reviewer verdict는 `done` 조건(§4.1 L131)이므로 reviewer CLI는 gate 경로다.

**대안**: 등급 4개로 쓴다. (i) kit 소유: sha256 pin + 실행 전 검증(차단). (ii) host toolchain: install 시 **경로** pin(v1 Python pin 방식) + digest는 `toolchain.observed` fact·캐시 키 입력(차단 없음; launcher Python만 v1대로 integrity). (iii) 프로젝트 도구: 대상 sha lockfile provisioning, lock 없으면 self-import 통과한 선언 PATH 명령(#18 참조). (iv) provider CLI: 경로 pin + 버전·digest를 `evidence.review.provenance`·`cost.call`에 기록, 차단 없음. L23: "gate·hook 경로의 실행 파일은 위 네 등급 중 하나로 분류돼 있어야 한다. 미분류 PATH 탐색·`npx @latest`는 금지." guard `test_no_unpinned_executable_in_gate_path`는 네 등급을 열거.

### 16. medium / D5 / L23 둘째 문장 "프로젝트 도구는 대상 sha의 lockfile에서 provisioning한다"는 G4(iii) 자신의 PATH fallback과 모순이고, 그 fallback의 self-import 검사는 주체가 정의되지 않아 B11(editable `.pth`로 leader import)이 바로 그 경우에 되살아난다

**근거**: 추천안 L63 "lock 없음 → 선언 PATH 명령(#286 3계층)이되 self-import 검사(선택 인터프리터로 **프로젝트 패키지**의 `__file__`이 checkout 아래인지)". `[project].name`≠import 이름, 다중 패키지, 패키지 없는 저장소(스크립트·Django 앱·테스트만 있는 repo)에서 "프로젝트 패키지"가 없다. "없으면 통과"면 사용자 PATH의 `<leader>/.venv/bin/pytest`(활성 venv) + editable `.pth`가 leader `src/`를 import하는 B11 경로가 그대로이고(`python -P`는 `.pth`를 끄지 않는다), "없으면 unavailable"이면 패키지 없는 Python 저장소는 필수 gate를 영원히 못 돈다. 원장 #286 L413은 3계층 선택을 **유지** 계약으로 둔다 — PATH 계층을 없애면 변경이다.

**대안**: L23 둘째 문장을 "프로젝트 도구는 대상 sha의 lockfile로 provisioning한다. lock이 없는 필수 gate는 profile의 인터프리터/패키지 선언(`provision`·`packages[]`)이 있을 때만 PATH 명령을 self-import 검사(선언된 패키지 전부가 checkout 아래) 뒤 실행하고, 선언이 없으면 `start`가 진단과 함께 거부한다. 선택 gate는 PATH fallback 허용"으로. #286 비고에 "PATH 계층은 선언 조건부"로 기록(유지→조건부 유지).

### 17. low / D5 / L29 "모든 **모델 CLI** 호출에 `cost.call`"은 1단계 worker(= 제어기가 spawn하지 않은 host 세션)에 대해 거짓이다

**근거**: 추천안 L159 "기록 주체는 그 프로세스를 spawn한 제어기", L141 1단계 worker는 host 세션 또는 `claude -p` 1개; G20 guard 이름은 "every **spawned** model cli"로 이미 좁혀져 있다. 설계 §13 L361 v1 `claude_usage` wrapper는 usage 기록용. **대안**: L29를 "제어기가 spawn한 모든 모델 CLI 호출에 `cost.call`; host 세션 worker의 usage는 wrapper가 있으면 기록, 없으면 `cost.call(kind=host, usd=null)` 결측 표기"로.

---

## 결정 목록에서 빠진, 사용자가 정해야 할 결정

| # | 결정 | 왜 지금 | 관련 |
|---|---|---|---|
| D6 | `execution: ci` 필수 gate의 1단계 의미: (iii) 로컬 실행 vs (i)/(ii) | 배포 python profile이 1단계에서 시작 가능한지가 걸림 | #1 |
| D7 | provider CLI 등급(경로 pin + 기록, 차단 없음)과 host toolchain digest의 차단 여부 | L23 문안이 이 둘을 결정해 버림 | #15 |
| D8 | 제어기 git config 격리(`GIT_CONFIG_GLOBAL`/`NOSYSTEM`, gpgsign off, include 대상 digest, verify 전후 digest bracket) | 1단계 INV-5가 열려 있음 | #3 |
| D9 | verify·reviewer 임시 checkout의 위치와 그 gitdir(`<common>/worktrees/<name>`)의 보호. 추천안 L22는 `worktrees/`를 어느 축에도 넣지 않는데, 1단계 worker(= `continue`를 실행하는 바로 그 세션)는 백그라운드 셸로 checkout 중인 트리·`HEAD`·`index`를 건드릴 수 있다(§9 조건 (3)의 전후 hash 사이 창). 최소: 임시 checkout을 runtime root 아래(= v1 사전 차단의 "runtime state" 리터럴 보호) + hash·digest bracket, 그리고 "1단계 INV-5는 v1 경계 강도"라는 명시 | 1단계 신뢰 모델의 핵심 | #3, G17 |
| D10 | `policy.network` 1단계 기본값과 uv env 4종 | verify provisioning 성립 조건 | #12 |
| D11 | profile `test_paths[]` 스키마 신설·기본값 | `test_first` node 성립 조건 | #2 |
| D12 | AGENTS L21(면제 동사 4개로 정정)·L34(git 2.43 / Python 3.11–3.13 matrix) 정정 | 추천안 L3 수정 범위에 없음 | #9 |
| D13 | CI principal의 status 축 처리(감사 fact만 vs 전제 조건) | `--no-approval`에서 출구 0 | #13 |
| D14 | D3을 "3단계 착수 시 재결정"으로 표기 | 1단계에 강제 fact 없음 | #13 |

## 기각된 옵션 재평가(프롬프트 항목 2)

- D1 (a) INV-3 문자 유지: 기각 타당 — v1 guard(`test_a_normal_leader_pull_does_not_stop_the_worker`, bound 중 ff)가 (a)를 직접 반증한다. (b′) 유지하되 위 #3–#9 수정.
- D2 B: 단독으로는 아니지만 B의 핵심(fixture reviewer로 done guard, 종료 조건 문구 정정)은 A에서도 필요하다(#10). A′ = A + B의 문구.
- D3 (ii): 1단계에서는 성립 불가(강제 fact 없음). 기각 타당, 단 3단계 재결정 표기.
- D4 (ii): (i)와 같은 결함(#1). 둘 다 아니고 (iii).
- D5 "본문 문안 그대로": 문안 자체가 모순(#15·#16)이라 그대로는 불가.

## D별 판정

| D | 판정 | 조건 |
|---|---|---|
| D1 | **수정 후 승인** | (b′) 유지. 제어기 git config 격리 + verify 전후 digest bracket(#3); (c) reflog 체인 정의·logAllRefUpdates 거부(#4); `packed-refs`/`gc.auto` 정정(#5); ack 시 binding snapshot 재캡처(#6); (d) 설명 축소(#7); ack 거부는 best-effort로 표기(#8); AGENTS 문안의 예외·policy·`.agent-flow/` 하위·3축·L21·L34 정정(#9) |
| D2 | **수정 후 승인** | A′: Landlock 2 profile 1단계 포함은 유지(실측 ABI 7로 실현 가능성 상향). 자동 CI done 경로 = Landlock 아래 fixture reviewer, 실제 provider는 수동 smoke(#10); Landlock allow-list 문구·verify checkout에 kit 자산 없음(#11); uv env·network 기본(#12) |
| D3 | **추천 승인(표기 조건부)** | (i) 1단계 유지. "3단계 재결정" 표기(#13), CI principal 처리 1줄(#13), ignored 임계 배너(#14) |
| D4 | **다른 옵션 권고 (iii)** | `execution: ci` 필수 gate를 1단계 verify에서 로컬 실행, 유예 경로 없음, `start` 거부 없음, #255 유지(#1); `test_paths` 스키마 결정(#2) |
| D5 | **수정 후 승인** | L23: 등급 4개(provider CLI 추가, host toolchain은 경로 pin + 관측)(#15); PATH fallback 조건부·self-import 주체 정의(#16); L29 host 세션 결측 표기(#17); L21·L34 함께 정정(#9) |


## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/stage1-gaps-recommendation.md (r1)의 "## 결정 필요" 절 D1–D5와, 각 결정이 기대는 본문 추천(G2·G3·G4·G6·G7·G20 등). 이 추천은 사용자가 그대로 승인할 예정이므로, 승인되면 무엇이 깨지는지를 찾는 것이 목적이다.
근거: docs/design/agent-flow-v2-design.md(정본), docs/regression-ledger/v2-mapping.md, docs/reviews/stage1-gaps-r0-*.md(이전 리뷰), references/v1@b421c977/ (원장 ledger.md·guards-index.md·tests/·AGENTS.md; 읽기 전용, 실행·import 금지), /home/user/agentFlow/AGENTS.md.
사용자 목표: 프로덕트 수준 하네스, LangGraph식 자유 조립 워크플로(§10 이후 개정). 추천이 이 방향을 막는지도 본다.

각 D마다:
1. 추천 옵션이 원장 계약(#N)·불변식 INV-1~6·AGENTS.md "하지 않을 것"을 위반하거나 새 구멍을 여는가. 구체적 공격 시나리오(입력·상태 → 잘못된 결과)로.
2. 기각된 옵션이 실제로는 더 나은가. 추천 근거가 사실과 맞는가(파일:줄로 확인).
3. 1단계 범위·비용·일정 측면에서 추천이 실현 가능한가(예: D2-A Landlock 1단계 포함의 실제 난이도, 컨테이너 git 2.43 < 요구 2.45 같은 환경 사실 포함).
4. AGENTS.md 개정 문안(D1·D5)이 다른 조항과 모순되거나 해석 여지가 있는가.
5. 결정 목록에서 빠진, 사용자가 정해야 할 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / D번호 / 주장 / 근거(파일:줄) / 대안`. 추정은 `[추정]`. 마지막에 D별 판정 표(추천 승인 / 수정 후 승인 / 다른 옵션 권고). 근거 없는 일반론 금지.
```
