# ThinkRail(JetBrains/thinkrail @7c9150c) 조사 — worktree·전체 구조

사용자 요청 조사(2026-10-27). 로컬 shallow clone을 읽기만 했고 코드는 실행하지 않았다. 원문: https://github.com/JetBrains/thinkrail/tree/7c9150c

# ThinkRail (JetBrains/thinkrail @7c9150c) worktree 관리 — 조사 메모

출처(로컬 shallow clone, 읽기만, 실행 안 함): `<thinkrail>/`
- `packages/server/src/workspaces/SPEC.md`(260줄), `workspaces.ts`(706줄), `architecture.md` 결정 6, `goal-and-requirements.md`.
- 원문 URL: https://github.com/JetBrains/thinkrail/blob/7c9150c/packages/server/src/workspaces/SPEC.md

## 사실
- project → workspace(git worktree, 자기 branch/cwd, `~/.thinkrail/worktrees/<project-slug>/<branch>`) → {chats, files, terminals}.
- kind: managed / `default`(project 폴더 = main working tree, 사용자 소유, 삭제·rename 금지, 자동 진입 없음) / `external`(기존 worktree attach, 잊을 수는 있으나 절대 변경 안 함).
- create: `worktree add -b --no-track`(원격 base가 upstream이 되면 push/pull이 base를 겨냥); `refs/remotes/<base>` 전체 이름으로 probe하고 같은 이름을 worktree add에 전달(축약형이 로컬 `origin/main` 브랜치와 모호); fetch 성공 판정은 exit code가 아니라 ref 존재(좁은 refspec은 exit 0인데 ref 없음); fetch 후 `rev-parse` 재확인(동시 prefetch race); `assertSafeRef`로 옵션 모양 ref 거부(신뢰할 수 없는 repo의 `--…` 브랜치, `symbolic-ref`는 허용함) — 사용자 지정 base뿐 아니라 HEAD에서 유도한 base도 무조건 검증; 브랜치 이름은 refs와 worktree 디렉터리 양쪽에 대해 유일; display name ≠ branch.
- `baseBranch`(생성 출처, 불변) vs `diffBase`(리뷰 기준, 재지정 가능) 두 필드.
- scratch dir: self-ignoring `*` `.gitignore`, symlink 구성요소 거부(lstat), `wx` exclusive create, 존재하면 덮지 않음, workspace root 부재 시 throw(부활 금지).
- registry `workspaces.json`(app data dir); await 뒤 재조회(stale snapshot이 동시 변경을 덮지 않게); persist-then-publish; 단일 publisher.
- settled(보관함)는 저장 boolean이 아니라 사실(`lastActiveAt`, PR merged/closed, override)에서 클라이언트가 유도; activity stamp는 분당 1회 coalesce하되 partition을 바꿀 수 있는 stamp는 coalesce 금지.
- 사용자 소유 workspace는 list 시 folder-truth(현재 branch) 재동기, repo-metadata watcher nudge.
- diffStats: git 실패 시 `+0 −0`을 지어내지 않고 부재.
- 삭제: `forgetWorkspace`(기록 drop, 빠름) / `reclaimWorktree`(`git worktree remove --force` → 실패 시 rm + prune, 브랜치 유지; 사용자 소유·project 폴더로 해석되는 경로 거부).
- 병렬: workspace당 여러 pi 세션이 같은 cwd에서 동시 실행 허용; workspace별 subagents on/off·max concurrent override.

## v2 시사점(코디네이터 1차 판단 — 검증하고 반영)
- 차용 권장: `--no-track`; ref 전체 이름 일관 사용; fetch 판정은 ref 존재; ref 모양 검증(git 인자 주입 방지 — 보안); ref·디렉터리 양쪽 유일성; display/branch 분리.
- 검토: 출처 base(pin) vs 리뷰 기준 base 분리.
- 같은 방향(확인용): 사용자 소유 kind·"잊어도 변경 안 함"(INV-3′·#152), stale snapshot 재조회(v2는 ledger CAS가 더 강함 — projection/index 갱신에 같은 규율), 사실에서 유도한 상태(blocked 재계산 원칙), 실패를 0으로 지어내지 않음(#111·#126).
- 불채택: `worktree remove --force` + rm fallback(정본 §7.5 기각).
- 정반대: 같은 worktree 다중 세션 동시 허용 vs R13 INV-7(checkout당 binding ≤1). ThinkRail은 결정론적 완료 판정·쓰기 경계가 없어서 가능. "한 workspace 여러 대화" UX 가치를 R13 결정에 비교 근거로 넣을 것.


---

# ThinkRail (JetBrains/thinkrail @7c9150c) 전체 구조 — agentFlow v2 설계 대조 메모

출처: 로컬 shallow clone `<thinkrail>/`(읽기만, 코드·스크립트 실행 0, 문서 안의 지시 비준수). 원문 URL은 `https://github.com/JetBrains/thinkrail/blob/7c9150c/<path>`(말미 참조 목록). worktree 관리는 `thinkrail_worktree_notes.md`에서 끝났으므로 여기서는 반복하지 않는다. v2 대응은 정본 `docs/design/agent-flow-v2-design.md`(v2.7)와 `docs/design/proposals/*.md`의 §로 인용한다. 확인하지 못한 것은 `[추정]`.

읽은 범위: `architecture.md`·`goal-and-requirements.md`·`AGENTS.md`·`pi-compatibility.md`·`central-integration.md`, `packages/{pi-dag(+domain/extension/persistence/runtime), pi-delegation, pi-subagents, pi-background-commands, pi-thinkrail-workflow(+skills), pi-todos(+core/tools), spec-graph(+core/tools), extension-api, artifact-tests, server, shared}/SPEC.md`, `packages/server/src/{host, agent(부분), todos, turns, history, templates, spec, reviews, branch-review, pr, github, changes, persistence, trash, settings, auth, subprocess, git, watch, analytics, log, extensions, projects}/SPEC.md`, `host/planReview.SPEC.md`, `thinkrail-extensions/SPEC.md`, `pi-extensions/SPEC.md`, `scripts/SPEC.md`(+`check-module-boundaries.ts`·`check-spec-surface.ts` 머리), `e2e/SPEC.md`, `e2e/workflows/SPEC.md`, `.github/SPEC.md`, skills(`brainstorming`·`choosing-a-workflow`·`setting-up-a-project`·`todos`·`spec-graph`). `packages/contracts/SPEC.md`(1043줄)·`apps/web/**`는 제목만.

---

## §0 한눈 요약

1. ThinkRail은 **pi 하나를 in-process로 품은 얇은 host + 타입드 wire + 독립 배포 UI**의 "agentic IDE"다. 목표는 워크플로 결정론이 아니라 "격리(worktree)·리뷰 가능·스펙 접지"이며, 워크플로는 **skills-only**(엔진·YAML·DAG 없음, `pi-thinkrail-workflow/skills/SPEC.md`)다.
2. v2와 **근본적으로 같은 것**: spec-first(설계가 코드를 이끈다, 경계가 바뀌면 spec 먼저), 모듈 경계를 기계 검사로 고정, 자기 신고 불신("workers approve nothing", "an LLM never decides pass", "agent-declared status is not proof"), 실패를 빈 상태로 읽지 않음, 영속화는 원자·inode/hard-link 결속·PID 회수 없음.
3. **근본적으로 다른 것**: (a) 상태 권위 — ThinkRail은 pi 세션 transcript + 파일(task-spec·todos JSON) + UI projection이고 v2는 append-only ledger + 순수 `next()`; (b) 완료 판정 — ThinkRail은 사람의 리뷰·approve(UI)이고 제어기 verify 재실행·2+ reviewer 같은 기계 전제가 없다; (c) 병렬 — subagent·다중 채팅이 **같은 checkout**을 공유하고(격리 없음, `WorkspaceProvider` seam만 선언) v2는 task ws + Landlock; (d) host — pi 전용이 원칙이고 v2는 host 중립.
4. 가장 가까운 짝은 **`pi-dag`**(미번들 durable DAG)다: `commandId`+`expectedVersion` CAS, receipt ≠ 완료, "no blind replay", 재시작은 paused, dead-owner는 ESRCH만 — v2 §5·§4.2·INV-9와 같은 방향이며 v2가 (ledger·verify·token fencing으로) 더 강하다.
5. 컨텍스트 지속의 답은 "phase마다 MD 넘기기"가 아니라 **읽기 도구로 끌어오는 살아 있는 spec graph + gitignored task-spec 파일 + 세션별 TODO 파일**이고, 매 프롬프트 주입은 **시도했다가 철회**했다(`pi-todos/SPEC.md`). 이는 v2 1b `prompt-context` hook을 기본 미채택(원칙 6)으로 두는 근거를 보강한다.
6. 프롬프트는 **캐시 친화**로 짠다: 항상 켜진 규칙은 "짧고 바이트 안정", pi `systemPromptOptions.sections`에 섹션 패치(전체 강제 금지), 자식 프롬프트는 "안정 자료 먼저(KV-cache prefix)". 가변 섹션(`pending-naming`)은 "채팅당 cache miss 1회"로 비용을 명시.
7. 스킬은 **프로젝트 형태로 자동 선택하지 않는다**: 설치는 repo 안 alias 디렉터리(`.claude/skills`·`.agents/skills`…)·개인 디렉터리·번들을 **제자리에서 읽고** 신뢰 게이트(trust·acknowledged·disabled)로 거르며, 형태 분기는 `setting-up-a-project` 라우터(specs 유무·코드 유무)에서 **워크플로**를 고르는 것뿐이다.
8. 차용 가치가 높은 것은 설계 원리보다 **운영 세부**다: subprocess 수명(완료=exit, 만료 시만 pgid kill), git argv 하드닝, PR/CI 판정 enum과 `gh` 호출 안전 규칙, scratch-index tree hash, reviewer verdict 거부 규칙, 모듈 경계·spec-surface 기계 검사.
9. 불채택이 분명한 것: 같은 checkout 다중 세션(R13 INV-7 정반대), 스킬 배치=활성(R14 K-S1 폐지 대상), last-writer-wins 데이터 디렉터리, 제품 analytics, living spec graph 엔진을 코어에(#316 경계).
10. v2가 더 강한 지점: INV-1/2 결정성, token fencing·reserve-then-spawn, verify 재실행·done 전제 고정, write_scope OS 강제(3단계), 비용 `null≠0`, host 중립 conformance.

---

## §1 전체 아키텍처

### 사실
- 세 고리(`architecture.md` Topology): engine host(`packages/server`+`shared`) / wire(`packages/contracts`, 버전·`server.welcome` protocol version) / UI(`apps/web`, 정적 자산으로 독립 배포). 결정 1: `apps/web`은 `contracts`·`locales`·`ui`·`extension-api/web`·`resource-renderers`·`ext-*/web`에만 의존(`server`·`shared` 금지). 결정 2: 런처는 얇고 host는 라이브러리, "한 기능 경로가 모든 배포를 관통" — 두 번째 환경이 필요하면 **기능 모듈에 좁은 port 하나**, 전역 platform adapter 금지.
- 결정 8 hydrate-then-stream: 클라이언트는 목격한 이벤트에 의존하지 않고 연결 시 현재 상태를 **읽은 뒤** 델타를 구독한다; 클라이언트는 "stateless projection", 도메인 권위 아님. `agent_end`는 attempt 경계일 뿐, `agent_settled`가 idle의 권위. 정규화 세션 상태 = 실행·입력 차단·큐 수·최근 완료를 **직교 fact**로 투영, needs-input은 level-triggered.
- 결정 10: 모든 의존 정확 버전 pin + 루트 catalog 단일 원천, **"specs never restate it"**(검증한 것은 "무엇을 확인했는지"만 적고 "pinned against vX"는 금지), `check:deps`로 강제.
- `AGENTS.md`: 모든 패키지·의미 있는 디렉터리에 `SPEC.md`(책임·공개 표면·허용 의존·금지 reach); 하위 모듈의 공개 표면은 `index.ts` barrel 하나; 형제 간 의존 엣지는 **부모 SPEC**이 소유; "경계를 옮기는 변경은 소유 spec을 먼저 고친다". 게이트: `check:deps`·`check:boundaries`(`scripts/check-module-boundaries.ts`의 `MODULE_RULES` 표 + 정적 import 검사, type-only·dynamic·re-export·relative 우회 포함)·`check:seams`·`check:spec-surface`(`public-surface-checked` 태그 spec의 백틱 식별자 목록 ↔ barrel 실제 export 양방향 일치, `scripts/SPEC.md`)·`check:i18n`·`check:compiler`.
- `packages/server/SPEC.md`: `host`가 유일한 composition root; 기능 모듈은 `host`를 import하지 않고 publisher-injection seam으로 push; 정책(설정→agent)은 host가 resolver로 주입; "No process isolation"·"No general cross-process state coordination(last-writer-wins 수용)"을 Get right에 명시.
- `pi-compatibility.md`: host가 pi를 보완한 workaround마다 owner·메커니즘·**removal gate**·재검증 테스트를 등록, 업그레이드마다 "설치 패키지의 export·구현"에 대조, "parity failure is evidence of drift, not permission to weaken the test". `central-integration.md`: 모듈 간 lifecycle 합성의 소유자 문서, **"Invariant 3 is currently violated and tracked by issue #287"** + post-mortem을 그대로 적음.

### v2 대응
§2 계층 계약(Host→Control은 `af` 명령만, Ext→Control은 bundle pin), §1 원칙 2(단일 writer)·3(ledger만으로 재진입)·7(arm과 제품 같은 코드), AGENTS.md "설계의 단일 정본… 설계를 먼저 고치고(PR에 §번호)", packaging r1 §6.2 crate 책임·경계 guard(`af-core` IO 금지 clippy/deny, R12 K3 `af-core→af-host` 의존 0), §21 미해결 목록, R12 §4.6 회귀 감지·`host-canary`, §8.2 host capability 표.

### 판정
- **같은 방향 확인**: spec-first·경계 우선·hydrate(= v2 `status` projection)·"위반 중인 불변식을 숨기지 않음"(v2 §21·INV-9 정직 서술).
- **차용 권장 ①**: 모듈(crate·디렉터리)별 "책임·공개 표면·허용 의존·금지 reach" 표를 정본에 두고 **기계 검사**(import 경계 + 공개 표면 ↔ 선언 일치)를 1a scaffold guard로. v2는 crate 4개 수준의 guard만 있다(packaging §6.2).
- **차용 권장 ②**: `pi-compatibility.md` 패턴(=adaptation registry with removal gates)을 R12 host adapter에 이식 — host별 workaround마다 `owner·removal_gate·recheck_tests`를 `assets/conformance.json` 옆 문서로.
- **차용 권장 ③**: 결정 10의 "정본은 버전을 재진술하지 않는다". 정본 §8.2 표는 `Claude CLI 2.1.310`·`Codex 0.164.0`을 적고 있어 R12 K7("버전은 마지막 검증 표시만")과 어긋난다.
- **불채택**: last-writer-wins 다중 host(v2 단일 writer·CAS), in-process 무격리(v2는 subprocess·sandbox).

### 문안 후보
- 정본 §2 끝에 추가: "모듈 경계표: 각 crate/디렉터리는 `{책임, 공개 표면(export 열거), 허용 의존, 금지 reach}`를 설계 §2.1 표에 선언한다. guard `test_crate_import_edges_match_design_table`(정적 import, type-only·re-export·relative 우회 포함)과 `test_declared_public_surface_equals_barrel_exports`(양방향)가 1a scaffold에서 RED→GREEN."
- R12 §3.6: "host adaptation registry — adapter가 host 결함·API 부재를 보완하는 코드마다 `{host, owner_module, mechanism, removal_gate, recheck_tests[]}`를 `docs/host-adaptations.md`에 등록한다. host 버전 bump는 등록 항목을 **설치 바이너리·문서에 대조**해 제거·유지(근거)·변경을 보고한다. parity 실패는 drift의 증거이지 테스트 완화 허가가 아니다."
- 정본 §8.2: "표의 버전 열은 삭제. 검증 버전은 `assets/conformance.json.last_verified_version`이 단일 원천이며 정본은 '무엇을 확인했는지'만 적는다."

---

## §2 워크플로·결정성

### 사실
- **워크플로 = 스킬**(`pi-thinkrail-workflow/skills/SPEC.md`): 역할 3종 Router(분류+handoff만)/Worker(한 워크플로의 단계)/Concept(규칙만, 끝 없음); 항상 켜진 `before_agent_start` 규칙 하나가 새 작업을 루트 라우터 `choosing-a-workflow`로 보냄; 이미 라우팅된 작업은 "활성 워크플로를 재개"(모델 기억 + task-spec). "**No runtime machinery** — skills-only(no YAML pipelines, DAG tools, or stage sessions): pipeline state is task-spec content; stage transitions are ordinary handoffs." 메타규칙 15개: 외부 도달 단위당 스킬 1개, description은 트리거만, <~150줄, 명시적 ending, say-once, gate는 "금지 + red flags" 형태, **규칙 14 verify-by-use는 "suspended"**(실행 기록이 gitignored 로컬 로그뿐이라 done-gate로 못 씀). `brainstorming`의 gate("Do not implement until the design is accepted")는 prose·red flag.
- **결정성·재개**: 라우팅은 LLM 분류, 재개는 transcript+task-spec, crash 복구는 pi 세션 JSONL(`history/SPEC.md`: compaction이 tree를 다시 쓰고 `buildSessionContext`로 해석). 상태 기계·검증 가능한 전이 없음.
- **`pi-todos`**: 세션별 JSON(`.thinkrail/context/todos/<sessionId>.json`), 파일이 진실(매 op 재읽기), group status는 **저장하지 않고 유도**, `in_progress`는 구조적으로 정확히 1개(자동 강등 보고), `todo_write`는 `(group title, step title)` 키로 **identity-preserving reconcile**(done·loose 보존, 제목 변경은 새 항목 — 수용된 한계), 도구 결과에 in-band nudge, done 시 `summary`/`verification`/`commitSubject` 필드, 플랜 요약은 PR body 형태.
- **`server/src/todos`**: host가 `in_progress`→`done` 전이를 **관찰**해 작업 창 baseline(미커밋 경로 집합+HEAD)을 사이드카에 기록하고 done 시 **delta 경로만** 커밋(`--no-verify`·`--literal-pathspecs`·index 바이트 복원). 커밋 4-gate(baseline 기록·외부 dirt 0·창 비공유·delta 비어있지 않음) 미충족이면 커밋 0 + 경로 목록 fallback; 창 안 커밋 adoption(단일 창일 때만); `unattributed`(어느 항목에도 귀속 안 되는 미커밋)와 `adoptedCommits`(소유자 없는 커밋)를 **정직 섹션**으로 매 읽기마다 유도; 리뷰 상태는 agent가 쓰는 JSON과 **분리된 사이드카**("an agent re-plan must never flip a review decision"); reconcile은 plan·baseline fingerprint CAS; `listTodos`는 읽기 장벽으로 in-flight reconcile 뒤에.
- **`pi-dag`**(번들 안 됨, UI 없음): mutation identity = 호출자 `commandId` + `expectedVersion`; receipt는 "durable intent의 확인이지 dispatch·소비·완료가 아님"; 노드는 불변 번호 attempt, attempt당 실제 pi 세션 1개; worker 도구 `dag_submit_result`/`dag_request_input`은 배치의 **유일한 도구**여야 하고 "not settlement"; 자동 수락 = settled `completed` ∧ `stop|toolUse` ∧ 유효 출력 ∧ gate 충족 ∧ intervention 해소, "Error/length/aborted/absent evidence never auto-accepts", "**Workers approve nothing**"; create는 paused; 재시작은 paused 복원, "uncertain dispatches need explicit reconciliation proving old work is no longer live. **No blind replay**"; 편집은 영향 하류를 stale로 표시·"never silently rerun"; snapshot CAS·closed schema fail-closed(모르는 필드는 settlement에서 제거, 다운그레이드 거부); 소유권은 hard-link owner record, "**Only `kill(pid,0)` ESRCH proves dead; EPERM/unknown block; age never authorizes takeover**"; "dispatch follows committed intent, then commits observation; no exactly-once external-side-effect claim"; 상한 128 nodes·512 connections·1 MiB 정의·16 MiB payload·32 MiB history(절단 아닌 거부).
- **plan review**(`host/planReview.SPEC.md`): 리뷰어는 숨은 delegation child, 결과는 promise(crash 복구 표면이 `catch` 하나로 축소), 모델 출력은 불신(엄격 파싱, `request_changes`에 finding 0이면 **실패한 리뷰**), "an approve is a verdict, not a settlement"(열린 finding이 있으면 approve 차단), auto-fix 1 cycle cap, plan당 리뷰 직렬, 재시작 시 pending mark 전부 소거.

### v2 대응
R1·R3(결정론·fact 전이), §10(정적 그래프·닫힌 kind·V01–V21·`next()` 해석기), §4.2 reserve-then-spawn·token fencing, §5 `append(expected_prev_hash)`·`edge.taken` 단일 전이, §9 evidence(verify 재실행·receipt/adoption 분리 G23·done 전제 고정 V10), §6 `blocked`는 핸들러 재계산, §14.1 장애 행렬·"crash 복구는 새 레코드를 만들지 않음", R11 `stale`/`revision`·D-R6 cancel/drain, §8.3 handoff 스키마, 원칙 6(측정 없이 default 아님), §10.6 eval_status·`inconclusive`.

### 판정
- **불채택(모델로서)**: skills-only 워크플로 — v2 R1·INV-1/2와 양립 불가. 규칙 14 "verify-by-use 보류"는 prose 워크플로가 측정 없이 떠돈다는 ThinkRail 자신의 증언이며 v2 원칙 6을 **확인**한다.
- **같은 방향 확인(강)**: `pi-dag`의 receipt≠완료·workers approve nothing·no blind replay·paused 복원·closed schema fail-closed·stale 표시 후 명시 retry ↔ v2 §5·§9·INV-9·R11. v2가 더 강함(검증 재실행·token·ledger 결정성).
- **차용 권장 ④**: dead-owner 판정 규칙의 문구 — v2 §4.2는 "시간 경과만으로 실패 처리 금지"까지만 있고 EPERM·불명 실패의 처분이 없다.
- **차용 권장 ⑤**: 상한 **표**(노드·엣지·정의 바이트·레코드 바이트·history 바이트)를 "절단이 아니라 거부"로 — v2 §14.2는 budget·시간·attempt·round·fuel·parallel·disk뿐.
- **차용 권장 ⑥**: plan step↔변경 귀속의 **정직 섹션**(`unattributed`) — v2 1단계(단일 int ws)는 task별 귀속이 없고 `write_scope_violation`(R11 D-R7)만 있다. `status`/review package에 "어느 task의 write_scope에도 속하지 않는 변경 경로 목록"을 유도값으로 노출.
- **같은 방향**: group status 유도(저장 안 함) ↔ v2 `blocked` 비저장; reconcile 제목 매칭 ↔ v2 `def_digest`(v2가 강함); 리뷰 상태 사이드카 분리 ↔ v2 단일 writer(v2가 강함).
- **차용 권장 ⑦**: reviewer verdict 규칙 — "request-changes인데 finding 0 = 판정 불능(재시도 1회→`review_unavailable`)". v2 §9는 verdict 파싱을 v1 규칙(#28·#34)에 맡기고 finding 유무를 말하지 않는다.
- 스킬 저작 메타규칙(역할 3종·외부 도달 단위·description=트리거·<150줄·명시적 ending·say-once)은 R14 manifest/entry skill 저작 지침으로 **차용 권장 ⑧**(§10·§11 참조).

### 문안 후보
- §4.2 `unknown` 문단에 추가: "생존 판정: `kill(pid,0)`이 `ESRCH`이고 `start_time`이 일치할 때만 사망으로 확정한다. `EPERM`·기타 오류·`start_time` 불일치(PID 재사용)는 `unknown` 유지이며 경과 시간은 어떤 경우에도 takeover 권한이 아니다(`test_dead_owner_requires_esrch_not_age`)."
- §14.2에 행 추가: "구조 상한(거부, 절단 없음): 전개 그래프 노드 ≤ 256·엣지 ≤ 1024, composition 원문 ≤ 1 MiB, ledger 레코드 ≤ 64 KiB, render ≤ `policy.skills.max_bytes.per_render`(R14), handoff ≤ 16 KiB(§8.3). 초과는 `start`/`continue` rc 2 또는 `blocked(io)`이며 읽기 경로는 결코 조용히 자르지 않는다. 값은 잠정 `[추정]`."
- §9 `evidence.review` 끝에: "verdict가 `request-changes`인데 구조화 finding이 0건이면 판정으로 세지 않는다 — 판정 불능과 같은 경로(round 비소비, 재시도 1회 → `blocked(review_unavailable)`). `approve`에는 finding이 없어도 된다."
- §9 integrity/§5 `status.detail`: "`unattributed[]`: `integration_base_oid..int HEAD` diff(+미커밋)의 변경 경로 중 어느 활성 task의 `write_scope`에도 들지 않는 경로. 매 `status`에서 유도(저장 안 함), 리뷰 패키지에 포함. 1단계 `write_scope: **`면 공집합이라 공허함을 배너로 표시."

---

## §3 컨텍스트·compact·지식 지속

### 사실
- **living spec graph**(`spec-graph/SPEC.md`): 코드 옆 `SPEC.md`가 frontmatter(`id`·`type`·`parent`·`depends-on`…)로 그래프를 이룸; `spec_grep/get/graph/create/update/delete/validate` 도구; 파일시스템이 진실이고 읽기 index는 `(mtimeMs,size)`로 매 호출 재검증(결코 stale 그래프를 내지 않음); 항상 켜진 규칙은 "**작업이 문서화된 경계·계약·불변식·결정에 지배되거나 그것을 바꿀 때만** spec을 보라, 국소 작업은 무관한 spec을 읽지 않는다"(proportional lookup). spec은 "코드가 말하지 않는 것"만, say-once.
- **temp docs**(`skills/SPEC.md` 규칙 8–9, `brainstorming/SKILL.md`): 작업 단위 설계·플랜은 `task-spec` 타입 파일 `.thinkrail/context/TASK-<slug>.md`(workspace의 gitignored `WORKSPACE_CONTEXT_DIR`, host가 worktree마다 seed, `.gitignore`=`*`; `shared/paths.ts`) — "the one temporary design artifact"; 살아 있는 동안 spec 도구가 스캔하고 끝나면 **durable spec으로 승격 후 삭제**("durable content is in the tree before its temp doc is cleaned up", "there is deliberately no separate plan artifact; the spec is the plan"). 즉 "phase마다 MD를 넘기는" 대신 **에이전트가 필요할 때 도구로 다시 읽는 파일 하나**를 둔다.
- **매 프롬프트 주입 철회**(`pi-todos/SPEC.md`): "We tried injecting the live list into every prompt and pulled it back — the tools + skill carry it instead." 규칙은 "awareness + 임계"만.
- **compaction**: pi 소유, host는 override·retry 0(`agent/SPEC.md` "Tool output and context recovery"); `compaction_end`는 `tokensBefore`/`estimatedTokensAfter`만 wire로; 상류 한계를 `pi-compatibility.md`에 기록("findCutPoint가 꼬리 tool pair를 통째로 유지, generateSummary 입력 예산 없음 — bounded tool results do not guarantee whole-request admission; **do not compensate with host retries**"); `history`는 compaction 뒤 tree를 pi와 같은 방식으로 해석해 index가 transcript와 어긋나지 않게.
- 도구 출력 상한 2,000줄/50 KiB, 초과는 private temp file(절단 아님); 스킬 sibling doc progressive disclosure; 자식 프롬프트 "stable material first"(§10).

### v2 대응
R2(압축·세션 교체 내성), 원칙 3·§8.3(`render(ledger, task)` SessionStart/PreCompact 재주입, token 없으면 빈 출력, handoff 16 KiB·"검증 결과 비상속"), R14 K-S2·§2.4(결정적 주입, 32/96/192 KiB 예산, 같은 attempt 안 본문 1회 + 참조 줄), §9·R11 D-R14(`.agent-flow/spec.md`를 int 브랜치에 커밋, `spec.observed`), 1b `prompt-context`(C-mid H2 통과 시에만), §0.3·#316(메모리 엔진 비도입), §12 `render.emitted.bytes`.

### 판정
- **같은 방향**: 작업 트리 안 spec artifact(ThinkRail task-spec gitignored·임시 vs v2 `spec.md` 커밋 — 차이는 수명·승인 모델이지 원리는 같음); "매 프롬프트 주입 철회"는 v2 1b `prompt-context` 기본 미채택(원칙 6·C-mid)을 **외부 사례로 보강**한다.
- **불채택**: living spec graph 엔진·`spec_*` 도구를 코어에(v2 범위 밖, #316 경계; 프로젝트 문서는 사용자 소유).
- **차용 권장 ⑨**: compaction 한계의 정직 서술 — v2 R2는 "한 화면 보장 안 함, 크기 기록"까지. "render가 예산 안이어도 host 압축이 whole-request admission을 보장하지 않으며 제어기는 retry·압축 override로 보상하지 않는다"를 §8.3·§21에 명시하고 `render.emitted.bytes`와 host `compaction` 이벤트(R12 `HostEvent.event: pre_compact|post_compact`)를 측정 입력으로.
- 차용(문구): "proportional lookup" 규칙을 entry skill에 — v2 스킬 주입은 결정적이지만 spec·evidence 요약을 얼마나 읽을지는 에이전트 몫.

### 문안 후보
- §8.3: "압축 내성의 한계(정직): `render` 바이트가 R14 예산 안이어도 host의 compaction·요약이 전체 요청 수용을 보장하지 않는다(ThinkRail `pi-compatibility.md` 상류 한계 관측과 동형). 제어기는 host 압축 설정을 덮거나 재시도로 보상하지 않으며, `render.emitted.bytes`·`HostEvent{post_compact}`·세션 교체 수를 C-mid S14 지표로 잰다."
- entry skill 규칙: "읽기는 비례적으로: 결속 spec rev·활성 task의 criteria·write_scope·최근 evidence 요약은 `render`가 준다; 그 밖의 설계 문서·이전 evidence는 작업이 그 경계를 바꿀 때만 `af status --detail`/파일로 읽는다."

---

## §4 병렬·위임

### 사실
- `pi-delegation/SPEC.md`: 생성 원시 하나(`createChild`, 직교 축 origin/visibility/interactive) + run loop를 소유하는 handle; **부모당 semaphore 기본 4·FIFO·라이브 재조정**(줄여도 실행 중은 안 멈춤); lineage = 저장 레이아웃(`<root>/<scope>/<parent>/<child>.jsonl`, index 없음) — **트리, DAG 아님**, join은 엔진 제어 흐름(`Promise.all`); wall-clock timeout 없음(`maxTurns` cap → steer "wrap-up" → abort); abort는 queued 상태도 취소; dispose cascade는 모든 자식을 **동기로 signal 후** await; 사용량은 run별 baseline 대비 **델타**; registry는 메모리(재시작 시 detached run 손실, transcript는 남음); 자식 loader는 "narrow by default"(확장 상속 없음, embedder curated set), raw session 비노출; `WorkspaceProvider` seam(git worktree/tmpdir/container 격리) 선언만, 미구현 조합은 **loud reject**("the seam is real, the dead code is not").
- `pi-subagents/SPEC.md`: `Agent`+`get_subagent_result`; 정의 우선순위 builtins→personal→project(**repo는 절대 shadow 불가**), project 정의는 trusted일 때만; builtin `worker` 프롬프트는 **git history/index 명령 금지**(`commit/add/stash/reset/push`) — "a child shares the parent's worktree and branch, so a self-commit fragments the parent's history"; detached 결과는 **정확히 한 번, 다음 step 경계**(push 또는 pull, pull이 push를 claim; 사용자 Stop은 wake 안 함); 결과 50k 상한, 실패해도 `details`·transcript 유지.
- `pi-background-commands/SPEC.md`: 세션당 활성 ≤8·종료 20 보존·출력 2,000줄/50 KiB; host 재시작 시 소실; "**never reconstruct control authority from a persisted PID**"; `&`/`nohup` 금지 안내(샌드박스 아님).
- host(`agent/SPEC.md`·`host/SPEC.md`): 위임 서비스는 workspace 단위, 전역 `subagentsEnabled`+workspace override, `subagentMaxConcurrent` 1–16; 자식은 **같은 checkout**; 자식 사용량은 부모 transcript에 `usage` 엔트리(watermark)로 누적하고 **pi 자체 합계와의 parity 테스트**를 bump마다; `turns/SPEC.md`: 변경 영수증은 "workspace의 구간이지 run의 저작권이 아님"(동시 채팅·사용자 편집이 섞여 보임).

### v2 대응
R4·§7.1(task ws, `base_oid` pin, gen+1), §7.3(`policy.max_parallel` 8, 포트 풀), §6 spawn(`start_new_session`, pgid SIGTERM→SIGKILL, token 폐기), §4.2 reserve-then-spawn, R13 K-M1·D-M1(1단계 같은 checkout 쓰기 분담 비보호 정직 서술, entry skill 규칙), INV-7, §9(subagent 쓰기는 부모 attempt 귀속 + `agent_id` 라벨), §16.2 `cost.call`, R12 §2.4 usage 합산.

### 판정
- **정반대(기록 유지)**: 자식·채팅이 같은 checkout 공유 vs v2 task ws(worktree 메모 참조). ThinkRail 자신이 `WorkspaceProvider` seam으로 공백을 인정한다 — v2가 더 강함.
- **차용 권장 ⑩**: 1단계 bound int ws에서 **subagent 금지 git 동사 목록**을 entry skill 규칙(R13 D-M1 배너)에 구체화 — ThinkRail builtin worker 프롬프트와 같은 집합 + `rebase/checkout/switch`.
- **차용 권장**: `maxTurns` cap → "wrap-up" steer → abort의 **우아한 상한**을 3단계 spawned worker에(v2는 wall-clock timeout → SIGTERM만). `[추정]`: Claude/Codex headless에 steer 채널이 없으므로 `--max-turns`(Claude) 뒤 handoff 작성 재프롬프트 1회로 대체.
- **같은 방향**: 정확히-한-번 결과 전달(push/pull claim) ↔ v2 collect의 `late: true`·token 불일치 거부(K-M2); PID로 권한 복원 금지 ↔ v2 `(pid,start_time)`·token(v2가 강함); 사용량 parity 테스트 ↔ R12 K8 host-canary에 **행 추가 권장**("host가 보고한 세션 누적치 ↔ `cost.call` 합산 차이 0").
- **불채택**: 메모리 registry(재시작 시 detached 손실) — v2 ledger.

### 문안 후보
- R13 §2.2/entry skill: "bound int ws 안에서 subagent(native 병렬)에게 허용되는 git은 읽기(`status/diff/log/show/blame`)뿐이다. `commit/add/stash/reset/push/rebase/checkout/switch/merge/tag`는 부모 세션만 실행한다 — 같은 checkout·같은 브랜치를 공유하므로 자식의 커밋은 부모 history를 조각내고 `evidence.tree` 턴 귀속을 깨뜨린다. 1단계는 OS 강제가 없으므로 배너·skill 규칙·S-M1 지표(`index.lock` 실패 수·staging 혼입 수)로만 본다."
- §6 worker spawn(3단계): "timeout 전 단계로 `policy.max_turns`(host가 지원하면 `--max-turns`)를 두고 도달 시 handoff 작성용 재프롬프트 1회 뒤 collect; wall-clock timeout은 그 뒤의 안전망이다 `[추정]`."
- R12 §4.6 K8 (e): "usage parity — reviewer/worker 호출의 `cost.call` 합산이 host CLI가 보고하는 세션 누적치와 일치하는지 L-H가 1 fixture에서 pin(ThinkRail `subagentUsage` parity 테스트 동형); provider CLI bump마다 재실행."

---

## §5 스킬·확장

### 사실
- **이식형 스킬 제자리 읽기**(`agent/SPEC.md` L761–802): 개인 alias Claude(`${CLAUDE_CONFIG_DIR:-~/.claude}/skills`)·Codex(`~/.codex/skills`)·Copilot·Gemini + **설치된 Claude 플러그인의 `skills/`**(`installed_plugins.json`의 `installPath`만, cache sweep 아님); 프로젝트 alias `.claude/skills`·`.github/skills`·`.gemini/skills`(+pi native `.pi/skills`·`.agents/skills`); "**pi remains the parser**"(vendor macro·hook·subagent는 흉내 내지 않음); 우선순위 pi native/configured → ThinkRail 번들 → personal → project(**repo는 shadow 불가**); alias 루트는 없어도 후보로 등록해 pull 뒤 reload가 집어감.
- **admission gate**: project alias 스킬은 "attacker-controlled for a clone and injected into the system prompt"라 스킬마다 `load|untrusted|pending-ack|disabled` — 입력 = 프로젝트 `trusted` + `acknowledgedSkills`(**trust 부여는 그 시점에 있던 스킬만 승인, 뒤에 나타난 스킬은 `pending-ack`**) + `disabledSkills/disabledGroups`(group = plugin·tier·`@plugins`) + workspace `skillOverrides`; trust gate가 toggle 층보다 먼저(on override가 untrusted를 풀 수 없음); 매 reload 재해석; watcher는 `skillChange: none|detected|unknown`(`watch/SPEC.md`, 100경로 cap과 무관하게 누적). pi-level trust(`Project.piResourceTrust`, `projects/SPEC.md`)는 별도 동의("no grandfathering": 필드 이전 레코드는 untrusted로 읽어 한 번 묻는다); 자식은 부모의 loaded trust ∧ 현재 record; revoke는 idle 채팅 즉시·busy는 settlement에 reload. MCP는 repo 정의 서버마다 **전체 엔트리 fingerprint 승인**, 엔트리가 바뀌면 lapse; "No write approves repository content the user has not reviewed".
- **확장**(`thinkrail-extensions/SPEC.md`·`extension-api/SPEC.md`·`server/src/extensions/SPEC.md`): 확장 = pi capability + `./server` 반쪽(host가 번들, named inline factory, `skillPackages` specifier) + `./web` 반쪽(tool renderer); 양쪽 **정적 registry 파일**로 조립(런타임 로딩 없음 — "React singleton, versioned UI API, security story first"가 미결이라 거부); 반쪽끼리 import 금지·`apps/web`은 `ext-*/web`만 — `check:boundaries`가 manifest에서 발견해 검사; on/off는 설정(`disabledExtensions`, 모르는 이름 유지); 배달 템플릿 "사용자 비가시 PR 3개".
- **포터블 패키지**(`pi-extensions/SPEC.md`): npm `@thinkrail/pi-<name>`; **vanilla-parity bar** — packed tarball을 저장소 밖 임시 agent dir에 pi 정책(`--legacy-peer-deps`)으로 설치, pi 자체 loader로 Node에서 로드, 진단 0·도구/스킬 등록·실 터미널 렌더 확인(`check:pi-packages`, provider 불요); Changesets·Trusted Publishing provenance; "versioning is a human step".
- 샌드박스: 없음(in-process, 무격리 수용); 스킬 본문은 trust 뒤에만 system prompt로.

### v2 대응
R14 K-S1–K-S15(스킬 = 노드에 붙는 pin된 프롬프트 조각, 결정적 주입, 계층 `local>user>project>team>kit`+`lock`, `host` tier 관측 전용, export는 명시 호출 전용, 예산 초과는 오류), §11, §13 4등급·"in-process 플러그인 노드 없음"(§10.4), R12 U2(등록 기계 로컬·untracked, `team.yaml`), §15 install 트랜잭션·`install-smoke`, R14 §2.5 `skill_changed` integrity flag·§7 공급망.

### 판정
- **같은 방향 확인**: repo가 개인·번들 스킬을 shadow 못 함(방향은 다름: ThinkRail은 project 최하위, v2는 `local>user>project>team>kit`+팀 `lock`; 둘 다 "저장소가 사용자를 가리지 못함"); 런타임 로딩 확장 거부 ↔ §10.4; MCP fingerprint 승인 lapse ↔ R14 `skill_changed`·R12 `team_pin_changed`.
- **불채택**: alias 디렉터리 배치=활성(ThinkRail) — R14 K-S1(배치=등록, 활성은 선언)·K-S2(제어기 주입)에 정면 배치; `host` tier는 관측만.
- **차용 권장 ⑪**: `acknowledgedSkills` 의미론 — "승인은 그 시점의 집합에 결속, 이후 출현은 pending" — R14 `project` tier의 `start` 시 `blob_oid` pin과 같은 방향이나 **run 간** 변화(동료 pull로 새 project 스킬 등장)는 R14 §2.3 "`--skills-digest` 확인"이 잡는다. 문안만 명확화.
- **차용 권장 ⑫**: vanilla-parity gate 형태를 R14 adapter `export_skills`의 L-H probe로 — "저장소 밖 격리 HOME에 export → host 자체 발견 경로(`/skills` 목록 등)에 나타나는가"를 host별 fixture로.
- 차용(소): `skillChange: none|detected|unknown` 3값 정직 — v2 `continue` 관측에서 스킬 디렉터리 변화를 `bundle_invalid`로만 보지 말고 "관측 불가"를 `unknown`으로 구분(INV-1 입력 아님, 진단).

### 문안 후보
- R14 §2.3: "직전 run 이후 `project`/`team` tier에 **새로 나타난** 스킬(선언 파일에 없는 등록)은 attach되지 않으며 `start` 배너 'pending: <name> (등록만, 미부착)'로 표시된다(ThinkRail `pending-ack` 동형). 부착은 사람의 `af skill attach` 또는 `team.yaml` 편집뿐이다."
- R14 §4.2/R12 §4.2 C-skill: "export parity probe: host별 격리 HOME/프로젝트 fixture에 `export_skills` 후 host 자체 열거(Claude `/skills` 출력·Codex `$skill` 카탈로그·OMP `/skill:` 목록 `[추정]`)에 이름이 나타나고 모델 자동 호출 플래그가 꺼져 있음을 n≥3으로 확인; 실패는 `degraded_delta.skill_export`."

---

## §6 리뷰·PR·검증

### 사실
- `reviews/SPEC.md`: 드래프트 코멘트는 anchor(`path`·`side`·`contentHash`·selector chain `lineRange/textQuote/structural/region`); `anchorState`(anchored/moved(sticky)/outdated)는 `status`와 직교; base 쪽 anchor는 commit oid로 pin(절대 worktree 줄 번호로 번역 안 함); 보낸 코멘트는 기록(삭제 불가, Clear는 archive); 에이전트 `resolve_comment`는 **자기에게 전달된 `sent` 코멘트만**(자기 draft 해소 불가 — 리뷰어가 finding을 내고 스스로 지우는 경로 차단); 패키지 속 동적 값은 entity-escape(경로로 코멘트 위조 방지); workspace당 직렬 lock; 사전 거부 시 draft로 rollback.
- `host/planReview.SPEC.md`: 리뷰어는 host 기본 모델(worker 상속 금지)·효과 명시; JSON verdict 엄격 파싱·finding 위치 검증; `request_changes`+finding 0 = 실패; approve는 열린 finding에 차단; auto-fix 1 cycle; plan당 직렬; 실패는 publish; 부팅 시 pending 소거.
- `branch-review/SPEC.md`: `gh pr list --json …` open 우선→settled 5행; checks는 **check당 최신 attempt 1회**: SUCCESS/NEUTRAL/SKIPPED pass, FAILURE/TIMED_OUT/CANCELLED/ACTION_REQUIRED/STARTUP_FAILURE fail, 미완·PENDING/EXPECTED pending, STALE 무시; fork PR 제외(head repo ≠ origin); 60s 캐시·single-flight·`reliable` 비트("no PR"도 캐시, 실패는 비캐시).
- `pr/SPEC.md`: `assertSafeRef(branch)` 먼저; 브랜치==base 거부; origin 아닌 base 거부; push는 비대화 env(`GIT_TERMINAL_PROMPT=0`, `LC_MESSAGES=C`+`LC_ALL`→`LC_CTYPE` 강등, 사용자 ssh 설정 없을 때만 `GIT_SSH_COMMAND=ssh -oBatchMode=yes`) + `PUSH_AUTH_FAILED` 분류; `gh`는 항상 `--repo <push URL slug>`, list는 `--head`+`--base` 둘 다, edit은 **번호**(브랜치 positional 금지), `--base` 명시, 변이는 60s + 모호 실패 뒤 **재조회**(중복 PR 방지), merge는 `--match-head-commit <HEAD>`·merge 뒤 상태 재읽기(queued ≠ merged), 원격 브랜치 삭제는 `gh --delete-branch` 대신 `git push --force-with-lease=<ref>:<tip> --delete`; `gh` 부재/미인증은 compare URL fallback + `ghProblem`.
- `shipping-a-pr` 스킬: "observed, never assumed"(행동 시점에 원격 상태를 새로 읽기); merge readiness `CLEAN`/`HAS_HOOKS`(caveat)/`UNKNOWN`(poll)/`BEHIND·DIRTY`(sync)/`BLOCKED·UNSTABLE`(비긍정); draft는 merge-ready 아님; 빈 check rollup은 indeterminate; 이미 최종 트리에서 돌린 검사는 재사용.
- `changes/SPEC.md`: host 소유 revert는 양쪽 sha-256 CAS, 클라이언트는 바이트를 보내지 않음, 삭제는 trash.
- `.github/SPEC.md`: 필수 체크 "CI passed" 집계 job 하나; 변경 분류기(allow-list 경로, Markdown은 제품 입력); job별 timeout "healthy의 몇 배"; Playwright 1회 retry·flaky 보고; `ci:flakes` 진단.

### v2 대응
§9 `evidence.review`(독립 2+, safe-mode, request-changes→fix round, `review_rounds_max`, 판정 불능 재시도 1회, provenance), §9 리뷰 diff 기준 pin·선형성, §10.8·G25(PR lifecycle은 별도 PR run: `ci_watch`·event 엣지·`ci_fix`·`approval{merge}`), §9 `evidence.ci{repo, sha, check_id, conclusion, observed_by, observation_seq}`, §7.4 DONE 후 push, §13 `gh`는 (ii) toolchain, §16.1 CI jobs, §19.

### 판정
- **같은 방향 확인**: 리뷰어 독립(별 세션·host 기본 모델 ↔ v2 별 subprocess·safe-mode)·모델 출력 불신·"observed, never assumed"(원칙 1).
- **차용 권장 ⑦**(§2 재언급): finding 0 request-changes 거부.
- **불채택**: finding 단위 상태 추적(열린 finding으로 approve 차단) — v2는 round마다 pin된 범위 전체를 재리뷰하고 verdict는 advisory라 더 단순·결정적. ThinkRail의 `reviewedShas` watermark는 v2 INV-5(`tree_hash == sha`)가 더 강하게 담당.
- **차용 권장 ⑬**: 6단계 `evidence.ci` **conclusion enum·집계 규칙**과 merge state 매핑(위 사실 그대로). 정본은 `conclusion` 값 집합이 비어 있다.
- **차용 권장 ⑭**: `gh`/push 호출 안전 규칙 표(DONE 후 push-watch·PR run 공통).
- **차용 권장(저장소 CI)**: "CI passed" 집계 필수 체크 + job timeout + 변경 분류기를 agentFlow repo CI(§16.1 `rust`·pytest·`landlock`·`install-smoke`)에.

### 문안 후보
- §9/§10.8 `evidence.ci`: "`conclusion ∈ {success, failure, pending, indeterminate}`로 제어기가 정규화한다: check마다 **최신 attempt만** 센다; SUCCESS/NEUTRAL/SKIPPED→success, FAILURE/TIMED_OUT/CANCELLED/ACTION_REQUIRED/STARTUP_FAILURE→failure, 미완·PENDING/EXPECTED→pending, STALE은 제외; rollup이 비어 있으면 `indeterminate`(green 아님); draft PR은 `merged` 전제 불충족; `mergeStateStatus`는 `CLEAN`만 `green`, `HAS_HOOKS`는 green+flag, `UNKNOWN`은 재관측(`wait`), `BEHIND|DIRTY`는 `ci_fix`로, `BLOCKED|UNSTABLE`은 비긍정. head repository가 origin이 아닌 PR은 이 run의 PR로 보지 않는다. 원문 payload는 저장하지 않고 digest만."
- §13 (iv)/§10.8 `gh` 규칙: "모든 `gh` 호출은 `--repo <origin push URL의 slug>`; 조회는 `--head`와 `--base` 둘 다; 편집·merge는 PR **번호**로(브랜치 positional 금지); `create`는 `--base` 명시, 변이 timeout 60s, 실패·모호 시 `pr list` 재조회로 중복 생성 방지; merge는 `--match-head-commit <int HEAD>` 뒤 상태 재읽기(queued는 merged 아님); 원격 브랜치 삭제는 `git push --force-with-lease=refs/heads/<b>:<tip> origin --delete refs/heads/<b>`; 브랜치명은 argv 진입 전 `assertSafeRef`."
- §7.4 push env: "push는 `GIT_TERMINAL_PROMPT=0`·`LC_MESSAGES=C`(`LC_ALL`은 `LC_CTYPE`로 강등)·사용자 `GIT_SSH_COMMAND`/`GIT_SSH`/`core.sshCommand`가 없을 때만 `GIT_SSH_COMMAND=ssh -oBatchMode=yes`; stderr 서명(`Permission denied (publickey)`·`could not read Username`·`Authentication failed`·`terminal prompts disabled`·`Host key verification failed`)은 `blocked(push_auth)`로 분류(enum, 원문 비저장)."

---

## §7 영속성·안정성

### 사실
- `persistence/SPEC.md`: 데이터 디렉터리 JSON, 원자 교체; 설치 UUID는 exclusive hard link; **주의 상태(receipts)만** 손상 시 `<file>.corrupt-<epoch>`로 옮기고 missing 취급(부팅 우선, 의도적 trade-off) — 반면 `reviews`는 "ENOENT만 없음, 파싱 실패는 throw·디스크 보존"(빈 리뷰로 덮지 않음); 타 상태는 lock 없음(last-writer-wins).
- `pi-dag/persistence/SPEC.md`: 번호 매긴 hard-link owner record(삭제·압축 안 함 → compare-then-unlink race 소멸), ESRCH만 사망 증명, `commit-unknown`은 동일 명령 재생으로, 파일 fsync 뒤 디렉터리 fsync(Windows EPERM 1건만 허용), 참조는 digest+size만(절대 경로 없음 → root 이동 가능).
- `subprocess/SPEC.md`: `runBounded` — **완료 = 자식 exit, 파이프 EOF 아님**(손자가 파이프를 쥐면 EOF가 안 옴 → 성공한 fetch가 timeout으로 보고되던 결함); deadline은 exit와 경쟁, 250ms drain grace는 그 뒤; **만료 시만 process group kill**(`setsid`), 정상 exit는 손자(ssh ControlMaster·credential daemon) 보존; `timeoutMs` 클램프(`Infinity`→최대, `NaN`→즉시 만료, 음수→즉시); env는 launch 스냅샷이 아닌 live `process.env`; stdin ignore·양 스트림 spawn 즉시 drain; 스트림 상한 없음(알려진 wart); `setsid`가 `/dev/tty` 프롬프트를 끊는 trade 명시.
- `git/SPEC.md`: 비동기 runner 55s(클라이언트 60s와 "손으로 맞춘 숫자 두 개" 정직 서술); "**a failed read is an error, never 'no changes'**"; 모든 rev를 `--end-of-options` … `--`로 괄호; `--literal-pathspecs`; `isSafeRef`는 `check-ref-format` 규칙을 in-process 재현, `assertSafeRef`는 **모든 변이 문**(사용자·repo 유래 ref, HEAD에서 유도한 것 포함); `resolveDiffRange` 단일 정의·`resolvedOriginalOid` 동결; `gitCommitPaths`는 index 파일 바이트 백업/복원·unmerged면 중단·`--no-verify`; `git log`는 NUL 구분·고정 arity + **bidi/zero-width 제거**; `snapshotWorktree`는 scratch `GIT_INDEX_FILE`에 `add -A`→`write-tree`(index·HEAD·reflog 무접촉, untracked 포함·ignored 제외); 사용자 ssh 클라이언트를 건드리는 안(BatchMode 주입)은 **시도 후 철회**(SSH_ASKPASS 파괴·환경변수 우선순위 역전).
- `watch/SPEC.md`: 변경 알림은 **데이터가 아닌 무효화 nudge**(읽기가 진실, 중복 무해); 300ms/1s/100경로 coalesce; inode 변화 시 재생성; 타이머 안 예외 격리.
- `settings/SPEC.md`: persist-before-publish, 갱신 키는 닫힌 집합·저장 키는 열린 집합(구버전 host가 신버전 설정 보존), 잘못된 값은 **전체 변이 거부**(clamp 금지).
- `trash/SPEC.md`: unlink 절대 금지, 실패는 throw 허용.
- `e2e/SPEC.md`·`e2e/workflows/SPEC.md`·`artifact-tests/SPEC.md`: lane별 hermetic HOME/PATH/data dir, fake `gh`·`ssh`·`central`·login-shell이 **argv 로그**를 남겨 "반응했는가 vs 재실행했는가"를 **횟수**로 단정; "screenshots are evidence, never the assertion"; flake 수리는 "blanket retries·sleep·단정 완화 금지, race guard로 교차를 강제, `page.clock`"; 워크플로 테스트는 "**an LLM never decides pass**"(바인딩 = 결정적 체크, LLM judge는 advisory); 실 아티팩트(바이너리·desktop·installer) smoke.
- `log/SPEC.md`: pino JSONL 회전, console 비포획, 메시지 원문·경로·payload 비기록, 닫힌 진단만; `analytics` 오류 보고는 allow-list·메시지 0.
- `AGENTS.md` handoff: "subtraction pass", 억제 주석(`@ts-ignore` 등) 금지.

### v2 대응
§5 저장 primitive(`O_NOFOLLOW` dir fd·`O_EXCL` tmp·fsync·0600)·flock inode·PID 회수 금지·CAS, AGENTS.md "손상을 빈 상태로 읽지 않음", §14.1 장애 행렬, INV-9·R13 §4.4(복구 폐쇄성, 환경 조치 범주), §7.2 제어기 git env(`core.hooksPath`·`GIT_CONFIG_GLOBAL`·`GIT_OPTIONAL_LOCKS=0`·`gc.auto=0`), §6 spawn pgid, §9 verify·reviewer timeout(#33·#179), §12 enum·redaction, §19 테스트 전략(black-box·장애 주입·동시성), R12 L-D/L-H, packaging §5.1 install 트랜잭션.

### 판정
- **같은 방향 확인**: 원자 쓰기·inode/hard-link 결속·PID 회수 없음·손상 fail-closed(권위 상태)·"실패를 빈 사실로 읽지 않음"(#111·#126)·닫힌 enum 로그·LLM judge 비바인딩·실 프로세스 black-box.
- **차용 권장 ⑮**: subprocess 수명 계약을 §6 worker/§9 verify·reviewer launcher에 명문화(완료=exit, 만료 시만 pgid kill, drain grace, 클램프). v2는 "timeout 시 pgid SIGTERM→5s→SIGKILL"만 있어 **정상 종료 뒤 손자(ssh ControlMaster) 보존**과 **EOF 대기 금지**가 빠져 있다 — verify 안 `git fetch`/`uv sync`에서 ThinkRail #209 동형 false timeout 가능.
- **차용 권장 ⑯**: git argv 하드닝 4종(`--end-of-options`+`--` 괄호, `--literal-pathspecs`, NUL 파싱+bidi/zero-width 제거, in-process `check-ref-format` + 모든 변이 문 `assertSafeRef`) — worktree 메모의 `assertSafeRef` 권고를 §7.2 일반 규칙으로 확장.
- **차용 권장 ⑰**: scratch-index `write-tree` tree hash — v2 §9 `evidence.tree`는 "HEAD sha + `status --porcelain` 빈 상태"이고 턴 단위 tree hash 계산 **방법**이 없다(worker가 `git add`를 안 했을 때 미커밋을 포함하는 hash가 필요).
- 차용(테스트): fake provider CLI/`gh` 바이너리 + argv 로그로 launcher guard(`test_worker_launcher_never_passes_sandbox_bypass_flags`·reviewer 격리 플래그)와 R12 L-D fixture를 **횟수** 단정으로.
- **불채택**: 권위 상태의 `.corrupt` 격리 후 빈 상태 부팅(v2 AGENTS.md 금지; v2 캐시·투영에만 #167 폐기 허용), last-writer-wins, 사용자 ssh 설정 변경(ThinkRail도 철회 — v2 §7.4 push env 문안은 "사용자 설정이 없을 때만"으로 제한).

### 문안 후보
- §6 "worker spawn" 뒤 "**bounded subprocess 계약**(verify·reviewer·toolchain probe·`gh`·git 관측 공통): (1) 완료 판정은 자식 **exit**이며 stdout/stderr EOF가 아니다(손자가 파이프를 상속해 EOF를 막아도 성공을 timeout으로 보고하지 않는다); (2) deadline은 exit와 경쟁하고 drain grace(250ms)는 그 뒤에 양 경로 모두 적용; (3) 만료 시만 `setsid` process group을 SIGTERM→SIGKILL, 정상 exit는 손자를 죽이지 않는다; (4) `timeout`은 `[0, 2^31-1]`로 클램프(`inf`는 최대, `NaN`·음수는 즉시 만료); (5) stdin은 닫고 양 스트림은 spawn 즉시 drain; (6) env는 `worker_env_allowlist`(§13)에서 호출 시점에 구성. guard: `test_bounded_run_completes_on_exit_with_pipe_holding_grandchild`·`test_expiry_kills_group_but_exit_preserves_grandchildren`."
- §7.2 제어기 git 호출 규칙 추가: "모든 rev 인자는 `--end-of-options` 뒤·`--` 앞에; 경로 인자는 `--literal-pathspecs`; `git log`/`for-each-ref` 출력은 NUL 구분 고정 arity로 읽고 표시 전 bidi·zero-width·제어문자를 제거; 사용자·저장소·HEAD 유래 ref는 변이 문마다 in-process `check-ref-format` 동치 검사(`assertSafeRef`, 길이 상한 없음)를 통과해야 argv에 들어간다."
- §9 `evidence.tree`: "턴 단위 tree hash = 실제 index를 scratch `GIT_INDEX_FILE`로 복사 → `add -A --ignore-errors`(ignored 제외, untracked 포함) → `write-tree` oid. HEAD·index·reflog를 움직이지 않으며 dangling tree는 `gc`가 수거한다. 실패(`fatal:`·timeout)는 hash 부재로 기록(0으로 지어내지 않음). evidenced 판정은 여전히 `status --porcelain` 빈 상태 + commit sha(INV-5)."

---

## §8 비용·관측

### 사실
- "pi owns cost; host exposes, doesn't recompute"(`AGENTS.md`): 채팅별 pi 보고 token/cost·`contextUsage`; 자식 사용량은 부모 transcript에 `usage` 엔트리(kind subagent, 합계만)로 증분 append(run별 watermark), **pi 자체 `getSessionStats`와 parity 테스트**(bump마다), 찢어진 append는 파일 절단 롤백(`pi-compatibility.md`); `compaction_end`는 토큰 수만; wire 모델에 list 가격만; `modelDefaults`는 "가장 싼 가격 모델"을 고를 때 **미가격 항목을 free/preview로 취급**(`agent/SPEC.md` L420).
- `analytics/SPEC.md`: PostHog personless, 닫힌 이벤트 어휘·bucket, **토큰·비용 수치 비수집**, 오류 보고는 allow-list(메시지 원문 0, 프레임 경로 정규화), `agent_run_settled`는 `agent_settled`만(attempt `agent_end` 아님) + 경과/재시도/압축 bucket, "A normal stop or agent-declared task/verification status is not proof of value"; 키는 릴리스에서 stamp되어 dev 빌드가 운영 데이터를 오염 못 함(2026-10-06 사고 기록); CI/test mute.
- `log/SPEC.md`: 구조화 JSONL, 닫힌 진단, console 비포획.
- Central quota: 숫자 allowlist만, 비영속.
- 워크플로 run 로그는 gitignored 로컬(`e2e/.workflow-runs.jsonl`) — 규칙 14 보류 사유.

### v2 대응
§16.2(`cost.call` 선기록·collect 확정·`usd=null≠0`·`pricing.json` pin·`kind=host` 결측), §12(ledger가 이벤트 소스, `events.jsonl` 파생·OTel `trace_id=run_id`, 지표, enum reason, redaction, 관측 실패는 Decision 불변), R12 §2.4(응답별 합산·dedup 키), K11 가명화·`af export --redact-identity`, 원칙 1.

### 판정
- **같은 방향**: 닫힌 어휘·메시지 원문 비기록·자기 신고 비증거·attempt≠settled 구분(v2 `worker.exited` vs `task.evidenced`).
- **v2가 더 강함**: 미가격은 `null`(ThinkRail은 선택 휴리스틱에서 free 취급 — 측정 입력으로 쓰면 왜곡).
- **차용 권장 ⑱**: usage parity 행(§4 문안), 릴리스 stamp된 exporter 키·dev/CI 기본 off(§12 외부 exporter 활성 조건), `agent_run_settled` bucket(`retries`·`compactions`)을 §12 지표에.
- **불채택**: 제품 analytics(PostHog)·설치 UUID 전송 — v2는 사용자 설정 exporter만.

### 문안 후보
- §12: "외부 exporter는 `policy.telemetry.endpoint`가 **명시**될 때만 켜지고 dev 빌드(`0.0.0-*`)·CI principal·`NODE_ENV=test` 상당(pytest harness)에서는 기본 꺼짐; 전송 속성은 enum·bucket·digest만(ThinkRail analytics allow-list 동형), 토큰·비용 수치는 `af cost`로만 읽는다. 지표에 `retries_per_attempt`·`compactions_per_attempt`(host 이벤트 관측) 추가."

---

## §9 host 지원

### 사실
- `goal-and-requirements.md` 원칙: "**pi is the only engine**, run in-process — no second runtime (no `claude-agent-sdk`)"; 비범위 "A second agent runtime, or any host-side agent loop or prompt assembly". 다른 에이전트 지원 계획 없음; `pi-compatibility.md`는 **pi 업그레이드** 호환성 등록부이지 다중 host 문서가 아니다.
- 다른 에이전트와의 접점은 (a) 그들의 **스킬 디렉터리를 제자리에서 읽기**(§5), (b) 포터블 패키지가 "vanilla pi"에서 돌 것(§5)뿐.
- in-process 때문에 얻는 것: 확장 훅(`before_agent_start`·`turn_end`·`agent_before_settle`·`tool_result`·`session_shutdown`)·자체 도구 등록(`set_title`·`ask_user_question`·`resolve_comment`·`request_review`)·`agent_settled` 권위·compaction 이벤트. pi 사실(`AGENTS.md`): `prompt()`는 스트리밍 중 throw(`steer`/`followUp` 사용), `agent_end`≠settled, `text_delta` append/`partialResult` replace; `message_update.usage`는 응답 누적(R12 §0.1과 일치).

### v2 대응
R12(host 중립 코어, 닫힌 adapter enum `{claude, codex, omp, pi, generic}`, degraded 정식 상태, L-D/L-H conformance, INV-2 부기), §8.2 capability 표, D-H12 3단계 spawned worker per host, "Pi: 이후".

### 판정
- **정반대 설계 선택**(단일 엔진 vs host 중립)이며 v2 R12의 요구 자체이므로 불채택. 다만 ThinkRail은 "pi adapter"의 **사실 자료**다: v2 Pi adapter(`map_event`)는 hook 대신 **pi 확장 이벤트**(`before_agent_start`·`turn_end`·`agent_before_settle`·`session_shutdown`)로 `HostEvent`를 만들 수 있고, 세션 id·usage·settled 경계가 공개 API에 있다 — `[추정]`: 이는 ThinkRail이 쓰는 SDK(`@earendil-works/pi-coding-agent`) 기준이며 v2 §13 (iv) provider CLI(`pi --mode json -p`) 경로에서 같은 이벤트가 나오는지는 미확인.
- **차용 권장**: R12 §8.2 Pi 열에 ThinkRail 관측 사실(agent_end≠settled, usage 누적, prompt() 스트리밍 중 거부, trust 미부여 headless 보호 자원 skip)을 `[문서: ThinkRail AGENTS.md/pi-compatibility.md]` 출처로 추가하고 adaptation registry(§1 ②)를 Pi 행부터 채운다.

---

## §10 (추가 축) 프롬프트·system prompt의 캐시 친화 구성

### 사실
- **섹션 패치, 전체 강제 금지**(`spec-graph/SPEC.md` "Knowledge delivery"): 항상 켜진 규칙은 `before_agent_start`에서 `systemPromptOptions.sections`의 자기 항목을 **제자리에서 mutate**하고 아무것도 반환하지 않는다 — "Returning `systemPrompt` forces the whole prompt: a cache miss on any change, where a named section is one diffed patch." 섹션은 `cwd` 뒤 꼬리 위치의 XML 블록. 같은 메커니즘을 `pi-thinkrail-workflow`·`pi-todos`가 쓴다.
- **짧고 바이트 안정**: `pi-thinkrail-workflow/SPEC.md` "Short and byte-stable so it rides every run without churning provider prompt-caching, and a pointer, not a restatement"; `pi-todos/SPEC.md` "The rule is deliberately short and byte-stable"(+ 라이브 목록 주입 철회).
- **자식 프롬프트 순서**(`pi-subagents/SPEC.md`): "Child system prompt = definition body → subagent bridge → env block (cwd, git branch, platform) — **stable material first** for KV-cache prefix reuse"; 결정 7에 gotgenes의 KV-cache 순서 채택 기록.
- **가변 섹션의 비용 명시**(`agent/SPEC.md` L690–698): 채팅·workspace 이름이 없을 때만 `pending-naming` 섹션을 붙이고, 둘 다 이름이 생기면 섹션이 사라져 "**costs one prompt-cache miss per chat, early in it**"; 확장 on/off는 "mid-session… bust the prompt cache"를 피하려 idle 때·settlement에 적용(L673·L686).
- 도구 집합 변경(`setActiveToolsByName`)은 system prompt를 활성 도구 guideline로 재구성 — 역시 idle/settlement에.
- history(`history/SPEC.md`): pi가 첫 요청에 전체 system message를, 이후 prompt/tool 변경은 **patch**로 영속 — ThinkRail이 아니라 pi 자체의 성질.
- `[추정]`: 사용자 턴마다 바뀌는 주입(task-spec 본문 등)은 없다 — 지식은 도구로 당겨온다(§3).

### v2 대응
§8.3 `render(ledger, task)`(header: run·node path·phase·결속 rev·허용 동사·금지 → prompt_ref → skills → 결속 fact·receipt 요약 → handoff; R14 §2.4), "같은 attempt 안 본문 1회·이후 참조 줄"(R14 D-S17), SessionStart/PreCompact 재주입, 1b `prompt-context`(매 프롬프트 주입 — `guidance_eligible`만), `render.emitted{render_digest, bytes}`.

### 판정
- **차용 권장 ⑲**: render 레이아웃을 **안정 prefix → 가변 suffix**로 규정하고 안정 부분의 digest를 `render.emitted`에 분리 기록 — v2 §8.3은 순서를 정하지 않았고 "결속 fact·evidence 요약"(가변)이 header와 섞일 수 있다. R14 §2.4의 `<<<skill …>>>` 블록은 attempt 안에서 바이트 안정이므로 prefix에 두고, 가변(결속 seq·pending delta·허용 동작·handoff)은 끝에.
- **같은 방향**: "live state 주입 철회"는 1b `prompt-context`를 `inconclusive` 기본으로 두는 v2 판단과 일치; "전체 강제 대신 섹션 패치"는 host hook이 `additionalContext`만 더하는 v2 1a와 같은 성질(hook은 system prompt를 못 바꾼다).

### 문안 후보
- §8.3 render 계약: "출력 순서는 **안정 prefix**(run id·bundle digest·composition id·node path·prompt_ref 본문·attach 스킬 본문 — 같은 attempt 안에서 바이트 동일) → **가변 suffix**(결속 spec/plan rev·현재 criteria·write_scope·evidence 요약·pending delta·허용 동사·handoff). `render.emitted`에 `prefix_digest`·`suffix_digest`를 따로 기록해 attempt 안 prefix 불변을 guard(`test_render_prefix_is_byte_stable_within_attempt`)로 고정하고 C-mid에서 provider cache hit 비율을 지표로 잰다(host가 노출할 때만, `[추정]`). 재주입(SessionStart/PreCompact)도 같은 바이트."

---

## §11 (추가 축) 프로젝트 형태에 따른 스킬 설치·선택

### 사실
- **형태 감지는 워크플로 라우팅에만 쓰인다**: `setting-up-a-project/SKILL.md`가 `spec_grep`/`spec_graph`와 파일 트리로 "specs 있음 / 비어 있음 / 실 코드 있음"을 판별해 `starting-a-new-project`·`importing-a-codebase`·review/extend로 보낸다. 언어·프레임워크·빌드 도구에 따른 스킬 선택·설치는 SPEC·스킬 어디에도 없다(`grep profile|language|framework|stack`로 확인; v1 agent-flow의 python/node profile 같은 개념 부재).
- **설치 = 디렉터리 배치 + 신뢰 게이트**(§5): 번들 스킬은 패키지 `pi.skills` manifest·`additionalSkillPaths`·compiled 바이너리는 **staged skills dir**(pi가 `SKILL.md`를 plain fs로 읽으므로 실 파일시스템 필요); 확장의 `skillPackages`는 specifier로 host가 stage; 프로젝트 스킬은 repo가 들고 온 alias 디렉터리를 **제자리에서** 읽고(복사·링크 없음) trust·acknowledged·disabled·workspace override로 거른다; 사용자가 Settings Skills manager에서 켜고 끈다(`skills.state`·`project.skills`·`workspace.setSkillOverride`).
- **선택은 모델**: 라우터 스킬이 작업을 분류하고(description = 트리거), `/skill:<name>`으로 사용자가 강제 로드, `disable-model-invocation` 류 플래그는 pi 기능(R14 §0.1). 세션 생성 전 카탈로그(`listSkillCommands`)는 "같은 trust gate"로 미리보기와 실제 세션이 어긋나지 않게.
- Project-shape 신호는 다른 곳에 있다: `project.hasSpecs`(Welcome "Set up project" 카드), `inspectProjectPath`(repo/initable/missing), PR 템플릿 발견(`.github/pull_request_template.md`…), `importing-a-codebase`가 "code + agent files"에서 spec graph를 유도.

### v2 대응
§7.1 profile 선택(`AGENT_FLOW_PROFILE`→명시→auto 설치 탐지→generic fallback, `bundle.pinned.profile`), R14 K-S12(profile 라우팅은 5단계 `routed` 출처, kit·profile 선언 스킬만), K-S1(배치=등록, 활성은 선언), K-S9(네 사용자 경로), §15 install(`--profile`).

### 판정
- **v2가 더 강함/더 많음**: v2는 profile(언어·toolchain) 단위 gate·verify·스킬 라우팅을 이미 갖고 있고 ThinkRail에는 대응물이 없다. ThinkRail에서 배울 것은 "형태 감지 → 라우팅"을 **스킬(router)**로 두고 엔진에 넣지 않은 점인데 v2에서는 profile `auto` 탐지가 `start` 1회 pin(INV-1)으로 이미 결정적이다 — 같은 방향, 차용 없음.
- **차용(소)**: 세션 전 카탈로그와 실제 세션이 "같은 gate"를 쓰는 **일치 guard** — R14 K-S9 "네 경로 동일 바이트" guard와 동형이므로 추가 문안 불요. `--dry-run` 미리보기(K-S9)가 그 자리다.
- **불채택**: 제자리 읽기 + 모델 선택(§5 사유).

---

## 차용 권장 상위 10

| # | 항목 | 근거(ThinkRail) | v2 반영 위치 | 단계 |
|---|---|---|---|---|
| 1 | 모듈 경계표 + 기계 검사(import 엣지·공개 표면↔선언 양방향) | `AGENTS.md`·`scripts/SPEC.md`·`check-module-boundaries.ts`·`check-spec-surface.ts` | 정본 §2.1 신설 표, packaging §6.2 guard | 1a(scaffold) |
| 2 | bounded subprocess 계약(완료=exit, 만료 시만 pgid kill, drain grace, 클램프, 손자 보존) | `subprocess/SPEC.md`, `git/SPEC.md` #209 post-mortem | §6 worker spawn·§9 verify·reviewer launcher | 1a(verify-evidence·review-landlock) |
| 3 | git argv 하드닝(`--end-of-options`/`--`, `--literal-pathspecs`, NUL+bidi 제거, in-process `check-ref-format`, 모든 변이 문 `assertSafeRef`) | `git/SPEC.md` | §7.2 제어기 git 호출 규칙 | 1a(start-ws·verify-evidence) |
| 4 | scratch-index `write-tree` 턴 단위 tree hash | `git/SPEC.md` `snapshotWorktree`, `turns/SPEC.md` | §9 `evidence.tree` 계산 규정 | 1a(verify-evidence) |
| 5 | reviewer verdict 규칙: request-changes + finding 0 = 판정 불능(재시도 1회→`review_unavailable`) | `host/planReview.SPEC.md` | §9 `evidence.review` | 1a(review-landlock) |
| 6 | `evidence.ci` conclusion/merge-state enum + `gh`·push 호출 안전 규칙 | `branch-review/SPEC.md`·`pr/SPEC.md`·`shipping-a-pr` | §9·§10.8·§13 (iv)·§7.4 | 6단계(PR run); push env는 3단계 push-watch |
| 7 | render **안정 prefix → 가변 suffix** + prefix digest guard; "live state 매 프롬프트 주입 철회" 근거 | `spec-graph/SPEC.md`·`pi-subagents/SPEC.md`·`pi-todos/SPEC.md`·`agent/SPEC.md` L698 | §8.3·R14 §2.4·§12 `render.emitted` | 1a(cost-graph render); 1b `prompt-context` 판정 근거 |
| 8 | host adaptation registry(workaround·owner·removal gate·재검증) + "정본은 버전 재진술 금지" | `pi-compatibility.md`·`architecture.md` 결정 10 | R12 §3.6·§4.6, 정본 §8.2 | 1b(host-conformance) |
| 9 | 1단계 shared-checkout subagent **금지 git 동사 목록** + `unattributed` 변경 경로 정직 섹션 | `pi-subagents/SPEC.md` builtin worker, `server/src/todos/SPEC.md` | R13 §2.2 entry skill·§5 `status.detail`·§9 | 1a(boundary-hooks·midrun-recorder) |
| 10 | dead-owner 판정(ESRCH만, EPERM/불명은 unknown, 경과 시간 무권한) + 구조 상한 표(거부, 절단 없음) | `pi-dag/persistence/SPEC.md`·`pi-dag/SPEC.md` 상한 | §4.2 `unknown`·§14.2 | 1a(ledger-core) / 상한은 5단계 validator |

차순위(본문 참조): 스킬 저작 메타규칙→R14 저작 지침(⑧), compaction 한계 정직 서술(⑨), export parity probe(⑫), usage parity 행(⑱), exporter 활성 조건(⑱), `maxTurns` wrap-up 상한(§4), fake CLI argv 로그 테스트(§7), "CI passed" 집계 체크(§6).

---

## 참조(원문 URL, `https://github.com/JetBrains/thinkrail/blob/7c9150c/` + path)
architecture.md · goal-and-requirements.md · AGENTS.md · pi-compatibility.md · central-integration.md · scripts/SPEC.md · scripts/check-module-boundaries.ts · scripts/check-spec-surface.ts · packages/server/SPEC.md · packages/server/src/host/SPEC.md · packages/server/src/host/planReview.SPEC.md · packages/server/src/agent/SPEC.md · packages/server/src/todos/SPEC.md · packages/server/src/turns/SPEC.md · packages/server/src/history/SPEC.md · packages/server/src/templates/SPEC.md · packages/server/src/spec/SPEC.md · packages/server/src/reviews/SPEC.md · packages/server/src/branch-review/SPEC.md · packages/server/src/pr/SPEC.md · packages/server/src/github/SPEC.md · packages/server/src/changes/SPEC.md · packages/server/src/persistence/SPEC.md · packages/server/src/trash/SPEC.md · packages/server/src/settings/SPEC.md · packages/server/src/auth/SPEC.md · packages/server/src/subprocess/SPEC.md · packages/server/src/git/SPEC.md · packages/server/src/watch/SPEC.md · packages/server/src/analytics/SPEC.md · packages/server/src/log/SPEC.md · packages/server/src/extensions/SPEC.md · packages/server/src/projects/SPEC.md · packages/shared/SPEC.md · packages/shared/src/paths.ts · packages/pi-dag/SPEC.md · packages/pi-dag/{domain,extension,persistence,runtime}/SPEC.md · packages/pi-delegation/SPEC.md · packages/pi-subagents/SPEC.md · packages/pi-background-commands/SPEC.md · packages/pi-thinkrail-workflow/SPEC.md · packages/pi-thinkrail-workflow/skills/SPEC.md · packages/pi-thinkrail-workflow/skills/{brainstorming,choosing-a-workflow,setting-up-a-project}/SKILL.md · packages/pi-todos/SPEC.md · packages/pi-todos/{core,tools}/SPEC.md · packages/pi-todos/skills/todos/SKILL.md · packages/spec-graph/SPEC.md · packages/spec-graph/{core,tools}/SPEC.md · packages/spec-graph/skills/spec-graph/SKILL.md · packages/extension-api/SPEC.md · thinkrail-extensions/SPEC.md · pi-extensions/SPEC.md · packages/artifact-tests/SPEC.md · e2e/SPEC.md · e2e/workflows/SPEC.md · .github/SPEC.md
