# R13 제안 — 멀티 작업 내성(multi-work tolerance): 한 세션 안의 병렬 · 여러 세션/run의 동시 실행 · 사람 손 없는 복구 (§0.1·§3·§4.3·§5·§6·§7·§8·§9·§12·§14·§18·§19·§20 보강)

상태: **r1 (r0 + 리뷰 반영, 채택).** 사용자 승인("추천대로 진행")에 따라 정본(`agent-flow-v2-design.md`)을 **v2.7**로 개정하고(§11), 대응표 비고(`multi r1`)를 맞췄다. 리뷰 원문: **C** = `docs/reviews/multi-work-r0-gpt6-astra.md`(GPT-6-astra, 14건 + 처분표 11행 + INV·D-M 판정), **D** = `docs/reviews/multi-work-r0-fable51.md`(Fable 5.1, A1–A23 + B–H + D-M 판정 + D-M11–D-M18 제안). 처분표는 §14. R12(`multi-host.md` r1)와 겹치는 결정은 **통합 결정 U1–U4**(§0.0, R12 r1 §0.0과 같은 번호·문구)로 하나만 둔다. 번호: 결정 `D-M<n>`(r1에서 D-M11–D-M18 추가), 공백 `GM<n>`, 불변식 INV-7~9(U3로 정본 번호 확정).
입력: r0, 리뷰 C·D, 정본 v2.6(§1·§3·§4·§5·§6·§7.1–§7.5·§8·§9·§12·§13·§14·§16·§18.2·§19·§20·§23), `packaging-install.md` r1(§0.1·§4.1·§4.2·§4.5·§5.1·§7·§9), `composition-graph.md` r1(§7.2 fan_out/join·§7.3), `midrun-conversation.md` r1(K8·D-R5·D-R15·D-R21·§7.2), `stage1-gaps-recommendation.md` r2(INV-3′·G2·G19·G21·G22·G24·D15), `multi-host.md` r1, `AGENTS.md`, 에픽 `docs/epic/origin-agent-flow-468.md`(§2 "실제 오류"·§5·부록 A), 원장·guard·hook 원문 `references/v1@b421c977/`(읽기 전용: `ledger.md` #65·#81·#86·#87·#89·#100·#103·#116·#123·#124·#136·#140·#146·#165·#167·#169·#182·#195·#196·#203·#210·#211·#216·#226·#291·#295·#327·#328·#370–#373; `hooks/worktree-tripwire.py:45-72`·`bind-host-worktree.py:35-73`·`guard-host-worktree.sh:50-57`·`record-command-run.py:1-40`; `tests/test_host_write_boundary.py:1784-1835,1885-1900,2284-2297,2316-2340`·`test_host_continue_receipt.py:444-470`·`test_bound_abort_recovery.py:150-165`·`test_worktree_isolation.py:905-925`·`test_hook_integrity.py:40-50`). `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음. v1 코드는 실행·import하지 않았다.

**사용자 요구(원문 취지)**: "하나의 에이전트에게 병렬로 작업을 시키면 hook 때문인지 작업이 깨지거나 worktree 설정이 잘못돼 status를 다시 복구해야 하는 복잡한 문제가 많았다. 애초에 문제가 생기지 않게." 판단 기준 1순위: **동료 여럿이 정상적으로 협업할 때 false block·수동 복구·작업 깨짐이 없을 것.** r1의 정직한 결론 하나를 먼저 적는다(C#1·D A13): **1단계는 한 checkout 안 subagent 간 동시 쓰기(같은 파일 덮어쓰기·staging 혼입·`index.lock` 경합)를 막지 않는다.** 1단계가 막는 것은 그 병렬이 **run 상태·binding·leader를 깨뜨리는 것**이고, 쓰기 분담의 제품 답은 3단계 `fan_out`(task ws)이다(D-M1). 이 사실을 결정문·배너·entry skill 규칙으로 드러낸다.

---

## 0.0 통합 결정 U1–U4 (R12 = R13 공통; 양쪽 문서에 같은 번호·문구)

| # | 통합 결정 | 소유 | 근거 리뷰 |
|---|---|---|---|
| **U1 take-over 프로토콜** | 사용자 동작은 `af continue --worktree int-<run> [--run <id>] --take-over` 1회(옵션, 새 동사·새 면제 아님). **CLI는 호출 세션을 모른다**(정본 D-R5)이므로 CLI 층의 take-over는 **attempt 회전**이다: 관측 → `attempt.reserved{task, attempt+1, nonce′, cause: takeover, supersedes_attempt, principal, recorded_by}` CAS append(**이것이 유일한 commit 지점**) → 이전 token 폐기(INV-4 host attempt 회전 = token 폐기만) → `cost.call(kind=host, incomplete)` 선기록 → stdout에 v1 호환 `status_json:`·`next_command:` 줄 + **`binding_takeover: <attempt>:<nonce_digest>` 줄** 출력. **전진 0**(take-over 호출은 관측·회전·출력까지; 다음 `continue`가 전진). hook 층(있을 때)은 PostToolUse bind가 그 줄을 읽어 새 binding `(session, checkout, run, attempt)`을 `O_EXCL` tmp + rename으로 쓰고 옛 binding을 `.superseded{by_attempt, at}`로 바꾼다. **binding은 저장된 권위가 아니라 ledger의 투영**: 유효 조건 = claim 존재 ∧ checkout 등록 identity 일치 ∧ `binding.attempt == 그 run의 최신 attempt` ∧ 이 checkout의 최신 binding이 이 세션(INV-7(ii)). crash 의미: ledger append **전** 사망 = 아무것도 안 바뀜; append **후** 사망 = 새 attempt가 소유(옛 세션은 attempt 불일치로 다음 호출부터 unbound, 새 세션은 다음 lifecycle 출력에서 bind) — ledger와 파일이 갈라지는 상태가 없다. 별도 티켓 파일·receipt 장치 없음(1a Claude에 receipt가 없다는 R13 §13 지적 해소). 반복 take-over는 attempt+1 멱등 회전, 다른 run에 bound된 세션·bound 세션 자신의 take-over는 hook이 거부(INV-7(ii)·#65·#86; 단일 세션 이동은 1단계 **미지원** — R13 D-M15), generic/degraded(hook 0)에서는 binding 개념이 없어 take-over = attempt 회전뿐이고 **둘째 세션 배타성은 보장되지 않는다**(`degraded_delta` 행). `blocked(attempt_held)`는 두지 않는다(INV-1로 계산 불가 — CLI가 세션을 모름). **1단계 한계(정직 서술)**: 옛 세션이 이미 실행 중인 도구 호출의 쓰기는 막지 못한다(host 세션 pid 없음) — 다음 호출부터 R1 차단, 섞인 상태는 `evidence.tree`·verify bracket이 잡는다; 3단계 spawned worker는 pgid 종료. take-over는 승인이 아니라 회전이므로 `authorized_by`를 쓰지 않고 `principal`(CLI principal 유도 D-R15)만 기록한다 | R13 D-M2·D-M14 ↔ R12 D-H7 | C#2·#3·#12 · D A2·A5·A22 · R12 A#10·B 1-3 |
| **U2 팀 공유 등록 — host 중립 원칙** | (1) **hook·skill 등록은 기계 로컬·untracked가 원칙**이고, 저장소에 tracked로 공유하는 것은 **host 무관 팀 pin 파일 하나**(`.agent-flow/team.yaml`, R12 D-H5)뿐이다. (2) 각 host의 로컬 등록 위치·형태는 **adapter의 `register` 동사**가 정한다(R12 r1 §3.2; Claude `.claude/settings.local.json`은 1a 구현 예시이지 팀 기제가 아니다). (3) 로컬 전용 파일이 없는 host는 install이 그 등록 파일을 `info/exclude`로 untracked 보장하고, 보장 불가(이미 tracked·`.claude`류 디렉터리 symlink·host discovery가 gitignore를 적용 `[추정]`)면 **그 host를 degraded(등록 0) + 안내**로 둔다 — 절대 경로를 tracked 파일에 merge하지 않는다. (4) int ws carry 규칙도 host 중립: adapter가 등록의 `scope ∈ {repo_root, cwd}`를 선언하고, `repo_root`(host가 저장소 루트/main checkout의 파일을 worktree 세션에서도 읽음)면 carry 없음, `cwd`면 `ws.allocated`가 int ws에 같은 managed 항목을 쓰고(`info/exclude`는 common dir라 int ws에도 적용) digest를 `ws.allocated.host_registrations{host→{file, digest, carry: none\|copied}}`로 기록(P17). (5) hook integrity(#100·#103)는 **managed 항목의 정규화 형태**(인용 정규화·realpath)만 비교하고 동료가 바꾼 비관리 키는 진단으로 분리한다 → 동료의 commit이 내 기록과 달라도 위반이 아니다(guard `test_registration_file_committed_by_another_machine_is_not_an_integrity_violation`). (6) tracked 공유 파일(`.claude/settings.json` 등)에 **이식형**(`"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af …` + realpath·digest 검증) 등록을 쓰는 것은 adapter optional capability `portable_registration`을 가진 host의 **opt-in**(`install --registration shared`, 1b)이지 기본이 아니다. (7) skill 배포 위치(entry 링크 `.claude/skills/agent-flow`·`.agents/skills`·`.omp/skills`…)는 adapter `register`의 책임이며 같은 untracked 원칙을 따른다 — 팀 스킬 추가·제거 UX는 **R14**(별도 제안)에서 | R12 D-H4·D-H5 ↔ R13 D-M3 | C#11 · D A8 · R12 A#8·#9·B 1-4 · 사용자 정정 |
| **U3 불변식 번호** | R13의 INV-7(단일 소유)·INV-8(run 소유 가변 상태 분리)·INV-9(복구 폐쇄성, **resume-closed / abort-only 2층**)을 정본 §4.3 INV 체계에 확정한다(문장은 이 문서 §5 = 정본 §4.3). R12는 새 INV를 만들지 않고 **INV-2 부기**("Decision은 host 종류·hook 유무·host 보고값과 무관")로 고정한다 | R13 §5 | D A1·A6 · C#5·#7 · R12 B 1-1 |
| **U4 보안 digest 집합 개정(정본 G19)** | `objects/info/commit-graph`·`info/grafts`를 보안 digest 집합에서 **제외하고 관측 축(기록만)으로 강등**한다 — 제어기 env(`core.commitGraph=false`·`GIT_GRAFT_FILE=/dev/null`)가 이미 면역이고, 1단계 worker는 host 세션이라 그 세션의 `git commit`·`fetch`가 git 기본값(`gc.auto`·`gc.writeCommitGraph`)으로 commit-graph를 다시 써 run이 **자기 유발 abort 전용 차단**에 빠진다. `shallow`는 **유지**(제어기 env로 면역이 안 되는 `--is-ancestor` 증명 입력; `start` 거부 + run 중 변화는 `repo_metadata_tampered`). 남는 집합: `refs/replace/`·`objects/info/alternates`·`shallow`·repo `config`(+include)·`hooks/`·`info/attributes` | R13 D-M5 | D A7 · C D-M5 |

---

## 0. 핵심 결정 (요약; r0 대비 바뀐 것은 **r1**)

| # | 결정 | 한 줄 근거 |
|---|---|---|
| K-M1 | **병렬 작업의 제품 단위는 attempt다.** host native 병렬(subagent·하위 스레드·병렬 도구 호출)은 그 세션이 속한 attempt 안의 병렬 — 같은 ws·token·binding. **r1**: 1단계는 같은 checkout 안 **쓰기 분담을 보호하지 않는다**(파일 덮어쓰기·staging 혼입·`index.lock` 경합 — C#1·D A13). entry skill 규칙 "한 ws에서 쓰기 작업을 subagent에 병렬 분담하지 말 것(읽기·분석·검증 분담만)" + `start` 배너 1줄; 제품 답은 3단계 `fan_out` | 세션 내부 분해는 제어기가 볼 수 없다 |
| K-M2 | **귀속 키는 `(ws, attempt)`**; `session_id`·`agent_id|null`·`cwd`는 라벨·R1 입력. **r1**: 레코드 수준 정리(dedup)는 예외로 명시(D A21); spool 귀속은 **collect 시점**의 ws 소유 attempt이며 늦은 기록은 `late: true` 진단(C#10) | #81·#86·#152 |
| K-M3 | **checkout당 live binding ≤ 1(INV-7(ii))**, 둘째 세션은 unbound + 출구 3개 안내. **r1**: take-over = **U1**(attempt 회전; commit 지점 = ledger; binding은 투영). 단일 세션의 checkout 이동은 1단계 **미지원**(D-M15 ★) | INV-4의 세션판 |
| K-M4 | **binding = 검증되는 캐시(투영).** 유효 조건 r1: claim 존재 ∧ 등록 identity 일치 ∧ `binding.attempt == 최신 attempt` ∧ 최신 binding이 이 세션. "run 비종결(projection)"은 **삭제**(hook이 ledger를 읽지 않게 — D A10); 종결 run의 stale claim은 `continue`/`abort` 재실행이 멱등 제거, install durable 판정은 stale claim을 **비활성**으로 센다(정본 §15 정정) | #81·`:1338` |
| K-M5 | spool ws당 1파일·`O_APPEND`·단일 write ≤ 4 KiB·절단 + sha256. **r1**: dedup 키 `(host, session_id, agent_id|null, tool_use_id)`이고 `tool_use_id=null`은 **dedup하지 않는다**(C#10·D A21); T1 단정은 "온전 또는 torn, 교차 없음"(FS 성질 단정 아님) | docstring 규약 |
| K-M6 | tripwire exit 2 = "leader가 변했다"의 정지 안내. **r1**: 정상 pull(HEAD 축 (a)–(d))은 tripwire도 통과(#165 `assert_leader_unchanged`) — k번 exit 2는 **status 축 편집**에만(D A14); k개 `continue`가 token을 k개 만들지 않게 token = `(run, report_digest)`, `observation_seq`는 기록만(D-M17) | #165·#169 |
| K-M7 | **같은 저장소의 여러 run 허용**(1a — D-R5 고아 run으로 이미 M≥2 존재). **r1 INV-8 재진술**: "run 소유 가변 상태의 분리" + **공유 입력 열거**(leader 3축·설치본·등록 파일·leader `.agent-flow/` 런타임 기록·git 등록부·objects·`info/`·두 lock·3단계 port lease) — "objects와 두 lock뿐"은 철회(D A6·C#7). 모호성 비해소: leader에서 M≥2면 `continue`·`abort`·`verify-done`·`render`는 `--run <id>`(전체 UUIDv7만) 필수, `status`는 목록(**binding 줄 없이**, D-M12). ws 생성 규칙은 ThinkRail 차용(`-b --no-track`·전체 ref·ref 모양 거부·ref/디렉터리 유일성·scratch dir 안전 생성 — §3.5, 정본 §7.1) | #136·#140 |
| K-M8 | 두 supervisor: 새 lock 없음(CAS). **r1**: 외부 효과(ws 생성·merge·branch -D·cleanup)는 **run ledger flock 아래**에서 tail 재확인 뒤 수행(직렬화), 3단계 `worker.started`는 **launcher 측**(fork 뒤 exec 전, `af` wrapper)이 append해 spawn–started 공백 폐쇄, 비부모 관측자의 `task.unknown`은 supervisor `(pid,start_time)` 사망 시에만·부모의 후행 `worker.exited` 허용(C#9·D A19) | §7.3 "새 lock은 ledger 하나" |
| K-M9 | **복구 폐쇄성(INV-9) 2층(r1, D A1·C#5·#6)**: **resume-closed** = Σ′ = {`status`, `continue [--approve] [--take-over] [--run]`, 사용자의 자기 leader·bound int ws git 동작} 안에서 같은 run이 활성 invocation을 잃지 않고 전진 Decision을 되찾는 상태 집합(재평가형 사유 전부 + §4.1 "결정적 복구(`continue`)" 행); **abort-only** = 상한 계열 + **고정 열거**(G24 잔여·ledger 손상·bundle_invalid·schema_ahead·`.git` 소실) — guard가 집합이 커지면 RED. **환경 조치**(디스크 확보·멈춘 프로세스 종료·git이 안내하는 `index.lock` 제거)는 Σ 밖의 명시 범주이며 `status`가 보고한다(D A12). `.agent-flow/`·runtime root·중앙 ws 루트·`.git/` 아래 파일의 **손 편집**은 0 | "status 수동 복구" 소멸 |
| K-M10 | **1a 포함(r1 재배치)**: 세션 내 병렬(T1·T4·T5·T12)·binding 검증·배타성·**U1**·`--run` selector·다중 run `status` 목록·INV-8 guard(T8 fixture)·T10·**U2·U4**(1a 결정)·recovery matrix v0(1a 사유 + 이름 없는 상태 3종)·T3 seam·ledger 손상 종결 마커. **1b**: T6 M=4 측정·`leader_ff` M≥2·`gc`·Codex/OMP parity·C-multi Stage A. **3단계**: task ws 배타성·T11·M×N×k·port lease·worker Landlock·G16·launcher 측 `worker.started` | PR 표 §7.1(R12 §6.1과 동일) |
| K-M11 | **기각 유지**: subagent별 자동 ws, 저장소 전역 lock, `unbind`/`repair`, 세션 수준 write 추적 표, hook으로 subagent 금지, 세션 liveness 추정 takeover, `agent_id` binding 키. **r1 추가 기각**: `blocked(attempt_held)`(INV-1), takeover 티켓/receipt 파일(ledger 투영으로 충분), 승인 token을 bound 세션 출력에만(#291 v1 호환 파괴·harness drive 파괴), 새 세대 int ws로 takeover(1단계 int ws는 run당 1개 — 3단계 task ws에서는 cancel + gen+1) | §8 |
| K-M12 | 사용자 확인(★): D-M1(비보호 명시 수용), D-M4(안내 문구), D-M11(stale lock 처분), D-M15(단일 세션 이동 미지원), D-M16(claim 투영·G24 개정) | §10 |

---

## 1. 요구·제약

### 1.1 정본 §0.1 R13 문안(r1, 채택)

| # | 요구 |
|---|---|
| R13 | **멀티 작업 내성.** 한 host 세션 안의 병렬(native subagent·하위 스레드·병렬 도구 호출), 같은 저장소의 여러 세션·여러 run·여러 사용자, 그 사이의 crash가 **run 상태·binding·leader를 깨뜨리거나 사람이 상태 파일을 고치게 만들지 않는다**. 병렬 작업의 제품 단위는 attempt(ws 1개 : running attempt ≤ 1, checkout당 live binding ≤ 1 — INV-7)이고, run 소유 가변 상태는 run별로 분리되며 공유 입력은 열거된다(INV-8), 모든 blocked·장애 상태는 resume-closed(`status`·`continue`·자기 git 동작) 또는 고정 열거된 abort-only로 분류되고 환경 조치는 명시 범주다(INV-9). 1단계는 한 checkout 안 subagent 간 **동시 쓰기 자체(덮어쓰기·staging 혼입·`index.lock`)를 막지 않으며** 쓰기 분담의 제품 답은 3단계 task ws다. 결정적 동시성·crash 주입 테스트(`tests/concurrency/`·`tests/recovery/`)와 host 수준 시나리오(C-multi)로 "손 편집 0·작업 보존"을 판정한다 |

### 1.2 정본이 이미 정한 것 — r0 그대로 + r1: D-R5(CLI는 세션을 모른다)·D-R15(principal 유도)·D-R21(PR 배치); packaging §5.1 (4) durable 판정(r1 정정: stale claim 비활성).

### 1.3 v1 사실 — r0 그대로 + r1 확인: `bind-host-worktree.py:71-73` bind 실패 exit 2; `test_host_write_boundary.py:1822-1832` unbound lifecycle 허용·`:2316-2340` 정상 ff 뒤 복구 명령 통과(tripwire가 ff를 통과시킴, D A14); `:2284-2297` 면제 docstring "자기 런을 진행시키는 명령"; `test_bound_abort_recovery.py:159` own-abort는 sibling 유지; `test_host_continue_receipt.py:444-470` 병렬 continue identity·모호 요청 미발급; `test_worktree_isolation.py:912` `index.lock`은 공유 gitdir 아래(`<common>/worktrees/<name>/index.lock`); 에픽 §5 "하나의 부모 세션이 여러 workspace 권한을 번갈아 주장하는 구조를 피한다"(D-M15 근거); Claude 문서: hook 설정 변경은 file watcher가 반영(`[문서]`, D A18의 "세션 시작 스냅샷"은 근거 없음), subagent 도구 이벤트는 `agent_id`·`agent_type` 포함, `SubagentStart` 존재(R12 §0.1).

### 1.4 AGENTS.md 대조 — r0 그대로 + r1: `--take-over`·`--run`은 옵션(동사 4개 불변)이되 **남의 binding을 대체하는 효과**이므로 전용 guard(unbound 호출자만·`--worktree` 필수·bound 세션 거부·다른 run bound 세션 거부·반복 멱등, C#12·D §D); 복구 동사는 `continue` 하나(`unbind`·`repair` 없음); PID 회수 금지 준수(멈춘 holder는 환경 조치, D A12); "손상을 빈 상태로 읽지 않음" 준수(손상 run의 int ws는 보호 집합에 남음); INV-7~9 3줄을 AGENTS.md에 추가.

---

## 2. 겹 1 — 한 host 세션 안의 병렬

### 2.1 v1 실패 사례 → 원인 분류 — r0 표 그대로. r1 정정: "병렬 도구 호출 중 사용자 pull → tripwire exit 2"는 **status 축 편집**의 사례로(정상 pull은 #165 완화 통과); 사용자가 "hook 때문"으로 의심한 깨짐의 유력 후보는 hook이 아니라 같은 checkout `index.lock` 경합·staging 혼입 `[추정]`(D A13) — C-multi S-M1이 센다.

### 2.2 허용/금지/격리 모델(K-M1·K-M2) — r0 표 그대로 + r1 행: "사용자의 두 번째 unbound 세션(leader)" 행의 출구 문구 확정(D-M4): `unbound — int-<run>은 세션 <id>(bind <ts>)에 결속. (1) 이어받기: af continue --worktree int-<run> --take-over (2) 새 run: af start --composition <id> (3) 무관한 작업: 별도 checkout(git worktree add <path>)에서 — leader 직접 편집은 run 중 차단`. **r1 명시(D-M1)**: subagent 허용 모델은 유지하되 1단계가 보호하지 않는 것(같은 ws 동시 쓰기)을 결정문·배너·skill 규칙으로 드러낸다; S-M3의 `af start` 기대는 D-R5와 일치시킨다(linked cwd rc 2 / leader cwd는 고아 run B 생성 + `status` 보고 + run A 불변 — C#4).

### 2.3 hook payload의 식별·귀속(r1)
- payload 필드·binding 조회(`host_session_key`만, `agent_id`는 키 아님)는 r0 그대로; 키 별칭은 R12 `HostEvent`(정규화 결과만 소비).
- **spool 레코드**: `{argv|argv_truncated, argv_sha256, cwd, exit_code|null, exit_source, host_reported_success|null, started, ended, host, session_id, agent_id|null, tool_use_id|null, attempt_hint|null}`. **귀속(r1)**: collect 시점에 그 ws를 소유한 attempt(ledger `ws.allocated ↔ attempt.reserved`). `continue`가 spool을 **offset watermark**까지 소비하므로 take-over·재시작 뒤 도착한 옛 레코드는 새 attempt에 `late: true`로 붙는다(진단; gate 아님). `attempt_hint` 불일치는 `attempt_hint_mismatch` flag.
- `evidence.command.actor = {kind: worker|host, session, agent_id|null}`; `af cost --by agent` 없음.
- **tripwire**: `host_session_key`의 binding snapshot과 leader 비교; HEAD 축 허용 이동은 통과(#165); status 축 변화는 k호출 모두 exit 2(정지 안내 ×k) → `continue` 1회가 `leader.observed`(변화 시만 기록) + token 1개(`(run, report_digest)`) → `--approve` 뒤 모두 통과.
- render: token으로만(#232·#344); subagent는 부모 env 상속; `SubagentStart` `session-render` 등록은 1b probe(D-M10; 이벤트 존재는 `[문서]`).

### 2.4 공유 append 표면의 동시성(K-M5·K-M6) — r0 그대로 + r1: spool dedup 키·null 비dedup; stamp cache `O_EXCL`+rename, 모양 불일치 폐기(#167), 멱등; binding 파일 `O_EXCL`+rename, **attempt 결속**(U1); Codex receipt `(thread, tool_call)` 키(#327).

### 2.5 남는 위험·탐지·복구(겹 1, r1 정정)

| 위험 | 탐지 | 복구 |
|---|---|---|
| **같은 ws 안 subagent 동시 쓰기**(덮어쓰기·staging 혼입·`index.lock`) | **1단계 없음**(정직) — `evidence.tree`는 합집합만 본다 | 없음(entry skill 규칙·배너; 3단계 `fan_out`) |
| subagent가 동적 경로로 leader에 씀 | tripwire(사후, leader만) → `continue` status 축 blocked | `continue --approve` 또는 사용자 복원 |
| subagent가 다른 run의 int ws에 동적 경로로 씀 | **없음**(sibling) — 그 run의 bracket·tree hash가 어긋남을 볼 뿐; **오염이 검증된다고 쓰지 않는다**(C#8) | 3단계 sandbox |
| `agent_id` 위조·결측 | 라벨 | — |
| 병렬 호출 중 사용자 **status 축 편집** → tripwire ×k | k번 안내 | `continue` 1회 → token 1개 → `--approve` |
| 병렬 호출 중 사용자 정상 pull | 없음(HEAD 축 (a)–(d) 통과, tripwire 통과) | — |
| 같은 세션의 `continue` ×2 | CAS: 하나 append, 다른 하나 재계산 — **둘째는 바뀐 ledger의 Decision**(같은 Decision 주장 철회, D A15) | 없음 |
| OMP exit 2 → isError(#467) | v2 shim(1b) exit 2 = 메시지 | guard |

---

## 3. 겹 2 — 여러 세션·여러 run의 동시 실행

### 3.1 v1 실패 사례 → 원인 — r0 그대로.

### 3.2 구조적 결정(K-M7·K-M8, r1)
- run 식별·배치·활성 판정(claim 표면·ledger durable)·stale claim fail-closed(survey는 보호)는 r0 그대로. **r1**: stale claim(ledger tail 종결)은 `status`가 `run aborted / claim stale → af continue --run <id>` 안내, `continue`·`abort` 재실행이 멱등 제거, install의 durable 판정에서 **비활성**(packaging §5.1 (4) 정정) — "run은 aborted인데 install이 안 된다"는 상태가 없다(D A10).
- **모호성 비해소**: leader에서 M≥2면 `continue`·`abort`·`verify-done`·`render`는 `--run <id>`(전체 UUIDv7, 접두어 불허) 필수, 없으면 목록(id·phase·int ws 경로·bound 세션 유무) + rc 2. **`status` 다중 run 출력(D-M12, D A9)**: `status_json:`·`next_command:` 줄을 **내지 않고** `detail`/`report` 목록만(행마다 `af status --worktree int-<run>`); `--worktree`/`--run` 지정 시에만 단일 run v1 호환 출력 → hook 층의 암묵 bind 없음(guard `test_leader_status_with_two_runs_emits_no_binding_line`). int ws 안은 그 run 고정.
- **binding 배타성·take-over = U1.** **둘째 세션의 비-takeover `continue`(D-M13, D A3·C#12)**: CLI는 세션을 모르므로 **같은 Decision을 계산·기록한다(INV-2) — 전진은 세션 소유가 아니라 ledger 소유**이며 결함이 아니다. 둘째 세션이 얻지 못하는 것은 쓰기(R1 unbound)·render(token 없음)·guidance(`guidance_eligible` 아님)이고 bind hook은 거부 + 출구 안내를 낸다(guard `test_continue_from_a_second_session_computes_the_same_decision_and_grants_no_write_or_render`). 승인 token을 bound 세션 출력에만 두는 안은 기각(K-M11).
- **두 supervisor(K-M8, D-M9)**: 외부 효과는 run ledger flock 아래 tail 재확인 뒤; 3단계 `worker.started`는 launcher 측 append; 비부모 `task.unknown` 조건·후행 `worker.exited` 허용; `policy.cas_retry`는 진행 있는 실패를 세지 않음.
- **다중 run과 leader**: 사용자 편집은 M개 run 전부 status 축 drift(공유의 대가, 숨기지 않음). `leader_ff: on_done`(D-M6): lock 아래 `git update-ref <leader> <new> <old>`(old OID CAS)로 조건(leader HEAD == `integration_base_oid` ∧ 다른 run 커밋 미포함)을 원자 검사, 아니면 `leader_ff.skipped{reason}`(run은 DONE); 다른 활성 run에는 기록된 ff(reflog 체인)라 HEAD 축 (a)–(d) 통과.
- **install**: 활성 run 하나라도 있으면 차단(#216, stale claim 제외); `status`가 "활성 run M개 — install 불가" 목록.
- **동료 여럿(다른 머신)**: 공유 상태는 remote·PR·**팀 pin 파일**뿐(U2). 등록 파일 ping-pong은 U2 (1)(5)로 소멸.
- **같은 머신 세션 여럿**: 세션마다 run 하나; 출구 3개(D-M4 문구).

### 3.3 다른 run의 손상이 전파되지 않음(§14.1 구체화, r1 INV-8 재진술) — 격리 단위(ledger·lock·claim·int/task ws·archive·secret·cache·cost)는 run별; **공유 입력 열거**: leader(3축 관측), 설치본·등록 파일(hook integrity, 설치 단위), leader `.agent-flow/` 런타임 기록(stamp cache·claim·binding 디렉터리 — 캐시·untrusted), git 등록부(run A의 int ws 생성은 run B의 보호 집합 입력을 **늘린다** — 바람직한 변화), objects·`info/`, 두 lock, 3단계 port lease. guard: (i) T8 Decision 바이트 동일, (ii) runtime root diff **allow-list**(`runs/A/**`·objects·두 lock·stamp cache·binding/claim의 A 항목), (iii) A의 손상·lock 점유가 B **자신의 ws 쓰기 허용**을 바꾸지 않음. C#7 반례 A(A의 등록 파일 손상 → A 복구가 install → B 종료 요구)는 **D-M16**(§4.1)으로 소멸: 등록 파일·편집 자산 소실은 install 없이 run이 계속된다.

### 3.4 남는 위험(겹 2, r1)

| 위험 | 탐지 | 복구 |
|---|---|---|
| 사용자 `git gc`·int ws 세션의 `gc --auto`로 commit-graph 변화 | **U4**: 관측 축 기록만 | 없음(blocked 아님) |
| 동료 tracked 등록 파일 변경 | **U2 (5)**: 비관리 키 변경은 진단 | 없음 |
| M개 run tripwire sweep p95 | §6.3 측정 | 배너 |
| 두 run 포트·DB | 3단계 port lease(D-M8) | — |
| 디스크 상한 | 생성 lock 아래 실제 free | ready 대기 |
| 신뢰할 수 없는 저장소의 옵션 모양 브랜치 이름(`--…`)·축약 ref의 로컬/원격 모호성·upstream 자동 설정 | ws 생성 규칙(§3.5, 정본 §7.1) | `start` rc 2(생성 전 거부) |
| **stale `index.lock`**(int ws; Bash timeout·병렬 `git add` kill) | `status`가 mtime·holder 부재로 **보고**(D-M11 ★) | 환경 조치: git이 안내하는 제거(사용자의 자기 int ws git 동작 ∈ Σ′) |
| ledger flock을 쥔 채 멈춘 `af` | `status`가 holder `(pid,start_time)` 보고 | 환경 조치(사람이 종료; PID 회수 금지) |
| hook이 아예 돌지 않는 세션(install 전 세션·trust 미부여·`--bare`) | R12 K8 (d) "hook silent(n)" 카드; bind 없음 → unbound 규칙은 hook이 없어 적용 안 됨(정직) | 안내(재시작·trust); degraded_delta |

### 3.5 외부 참고 — JetBrains ThinkRail worktree 관리(@7c9150c; 조사 메모, 읽기만 — 정본 §28에 처분표)
ThinkRail(project → workspace(git worktree) → {chats, files, terminals})은 결정론적 완료 판정·쓰기 경계가 없는 workspace 관리자다. v2에 가져오는 것은 **git 조작의 안전 규칙**이고, 정반대인 것은 **세션 모델**이다.
- **차용(정본 §7.1 ws 생성 규칙 (1)–(5), 1a `start-ws`)**: `worktree add -b --no-track`(remote base가 upstream이 되면 worker의 push/pull이 base를 겨냥) · ref는 **전체 이름**으로만(축약형은 로컬 `origin/main` 브랜치와 모호) · 모든 ref 인자(profile base·`target_ref`·HEAD 유도 base·`--reuse-existing-worktree` 대상·`--run`)에 **`assertSafeRef`식 옵션 모양 거부** + `git check-ref-format --branch`(신뢰할 수 없는 저장소의 `--…` 브랜치가 git 인자가 되는 보안 경로) · 이름은 ref·디렉터리 **양쪽** 유일(run_id 기반 이름 #144로 구조적 성립, 생성 lock 아래 존재 검사) · display name ≠ branch · fetch 성공 판정은 ref 존재 + `rev-parse` 재확인(6단계 PR run) · scratch dir self-ignoring `*`·symlink 구성요소 lstat 거부·`O_EXCL`·root 부재 시 부활 금지(`.agent-flow-scratch/`). guard `test_worktree_add_uses_full_ref_names_no_track_and_rejects_option_shaped_refs`.
- **같은 방향(확인용)**: `default`/`external` kind("잊을 수는 있으나 절대 변경 안 함") = INV-3′·#152; await 뒤 재조회·persist-then-publish = v2 ledger CAS가 더 강함(projection·index 갱신에 같은 규율); settled를 사실에서 유도 = `blocked` 재계산 원칙; diffStats 실패 시 `+0 −0`을 지어내지 않음 = #111·#126.
- **개념만**: `baseBranch`(불변) vs `diffBase`(재지정 가능) — v2는 둘 다 pin(`base_oid`·`integration_base_oid..`, r2 G11); 재지정은 live 재해석이라 불채택.
- **불채택**: `reclaimWorktree`(`worktree remove --force` → 실패 시 `rm` + `prune`) — 정본 §7.5 그대로(소유·통합·미커밋 0·ignored 소유 증명·archive 봉인 전부 증명한 ws만).
- **정반대 — 비교 근거로 기각(D-M2 결정문)**: ThinkRail은 **같은 workspace(같은 cwd)에서 여러 pi 세션 동시 실행**을 허용하고 workspace별 subagent on/off·max concurrent를 둔다. "한 workspace 여러 대화" UX 가치(사용자가 같은 checkout에서 대화를 나눠 띄우고 터미널을 섞어 쓰는 편의)는 실재한다. 그러나 그것이 가능한 이유는 완료 판정·쓰기 경계·attempt 소유가 없기 때문이고, 같은 index·working tree를 여러 세션이 동시에 쓰면 staging 혼입·`index.lock` 경합·귀속 불가(에픽 부록 A·C#1)가 바로 사용자가 호소한 "작업이 깨진다"다. R13은 **결정론·쓰기 경계**를 택한다: checkout당 live binding ≤1(INV-7(ii)) + take-over(U1); 둘째 세션은 읽기(`status`)와 같은 Decision의 `continue`(D-M13)까지 허용되고 쓰기 소유는 하나다. UX 손실은 D-M15(단일 세션 이동 미지원)·C-multi `new_session_redirects`로 측정해 3단계(task ws fan_out)에서 재판정한다.

---

## 4. 겹 3 — 복구가 사람 손을 타지 않는다

### 4.1 v1 수동 복구 계열 → v2 처분(r1 개정·추가 행)

| 계열 | v1 증상 | v2 처분 | 층 |
|---|---|---|---|
| binding 잔류·오염 | #81·`:1338`·세션 교체 | binding = ledger 투영(K-M4·U1), 배타성·take-over, `start` 실패 잔류 0 | 상태 존재 불가 |
| **단일 세션이 두 run을 오감(r1 추가, D A4)** | `already bound`, "설정이 잘못됐다"로 경험 | **1단계 미지원(D-M15 ★)** — 거부 메시지 "이 세션은 run A에 결속. run B는 새 세션에서"; C-multi로 빈도 측정 | 미지원 명시 |
| stale leader baseline | #89·#165 | INV-3′ 3축; status 축 `continue --approve`(token = `(run, report_digest)`) | resume-closed |
| worktree 등록·상태 불일치 | #116·#136·#312·#218·`:1338` | ws 식별 = 경로 + inode; `ws.observed{present\|absent\|replaced}`; absent → 멱등 재생성; replaced(task) → gen+1; replaced(int) → `claim_missing` → abort-only | resume-closed / abort-only(int replaced) |
| cursor·marker | #237·#239·#180·#224·#210 | 없음 | 상태 존재 불가 |
| stale lease·lock | #124·#140·#226·#211 | flock 커널 해제·inode·PID 회수 금지; **살아 있는 holder는 환경 조치**(D A12) | 상태 존재 불가 / 환경 조치 |
| hook integrity | #100·#103 | **r1(D-M16)**: `blocked(hook_integrity)`는 **실행 표면**(kit 바이너리·managed 등록 항목·gitconfig·OMP TS) 불일치만; 동료 비관리 키·형태 차이는 진단(U2 (5)); 복구는 run 종료 뒤 `install` — run 중엔 abort-only 고정 열거 | abort-only(열거) |
| **`.agent-flow/` 편집 자산·claim 소실(G24 개정, D-M16 ★, D A11)** | `git clean -fdx` | 편집 자산(profiles·skills·templates·symlink) 소실 = `status` 배너 + run은 **bundle 사본으로 계속**(§15) — `hook_integrity` 아님; claim 소실 = `continue`가 ledger `ws.allocated`에서 **멱등 재생성**(claim은 투영); `claim_missing`은 int ws 자체 부재/교체만 → abort-only | resume-closed(자산·claim) / abort-only(int ws 소실) |
| stale claim(종결 run) | abort append 뒤 claim 제거 전 사망 | `status` 안내 + `continue`/`abort --run` 멱등 제거; install 비활성 판정 | resume-closed |
| install 중단 | journal | `install` 재실행 재개 | 결정적(run 밖) |
| 고아 worker | timeout 뒤 쓰기 | token 폐기 + pgid + `continue` 종료(3단계 launcher 측 started) | resume-closed |
| Codex receipt 잔류 | #327 | 만료 무시·`gc`(1b) — guidance receipt와 take-over는 별개 장치(take-over는 ledger 회전, C 처분표) | 무해 |
| hook crash | #203 | PreToolUse 예외 exit 0; PostToolUse bind 실패 exit 2 + stderr(v1, D A20); spawn 실패·timeout·hang은 host adapter 시험(C 처분표) | 상태 존재 불가 |
| **ledger 손상(r1 추가, C#5)** | hash chain 불일치 | `blocked(ledger_corrupt)`; `abort --run <id>`는 ledger를 **수정하지 않고**(INV-6) `fsck` 마지막 유효 지점 보고 + 손상 원본 바이트 archive 봉인(`corrupt: true`) + sidecar 종결 마커 `runs/<id>/aborted.json{last_valid_hash}` — install durable 판정은 "손상 ∧ 마커 없음"일 때만 차단 | abort-only(열거) |
| **디스크 full·멈춘 holder(r1 추가)** | append 불가 | **환경 조치**(Σ 밖, 보장 범위 제외 명시) | 환경 조치 |
| **stale `index.lock`(r1 추가)** | git 실패 | `status` 보고; 제거는 사용자의 자기 int ws git 동작(D-M11 ★) | 환경 조치 |

### 4.2 "존재할 수 없는 상태" — r0 그대로(저장된 권위는 ledger·git 둘; 런타임 기록은 투영·캐시·untrusted). r1: binding·claim이 **ledger 투영**임을 명시(U1·D-M16).

### 4.3 복구 표 — r0 행 + r1 행(둘째 세션/stale claim/ledger 손상/index.lock/편집 자산 소실)은 §4.1에 통합.

### 4.4 "수동 복구 0" 판정(r1, INV-9 2층)
- **Σ′(resume-closed)** = {`af status`, `af continue [--approve] [--take-over] [--run]`, 사용자의 자기 leader·bound int ws에 대한 git 동작}. **Σ(abort-only)** = Σ′ ∪ {`af abort [--run]`, run 종료 뒤 `install`, `start --reuse-existing-worktree`}. **환경 조치** = 디스크 확보·멈춘 프로세스 종료·git이 안내하는 `index.lock` 제거 — `status`가 보고하고 보장 범위 밖임을 명시. **금지 단계**(어느 층에서도 0) = `.agent-flow/`·runtime root·중앙 ws 루트·`.git/` 아래 파일의 생성·편집·삭제(git 안내 lock 제거 제외), `git worktree remove --force`, 제품 프로세스 `kill`(환경 조치 제외).
- **판정(recovery matrix, §6.4)**: 상태 S마다 (층, 허용 종단) 사전등록 — 정상 병렬·세션 재개·제품 crash는 **작업 보존 재개**(같은 run_id·활성 invocation 유지·int ws HEAD 보존)가 종단이고 `aborted`는 실패; 취소 요청은 `aborted`; 실제 예산 소진은 상한 blocked(C#6). 복구 명령 수·새 run 수·손실 작업(int ws 미커밋 diff 소실) 집계. "abort-only 집합 == 고정 열거"를 guard가 단정.
- **host 수준(C-multi)**: transcript 금지 단계 0 + **실제 파일·프로세스 효과 검사**(C#13).
- **운영 지표**: blocked 사유별 `resolved_by ∈ {continue, approve, take-over, abort, install, env, none}` 7일 집계; `none`·`env`는 "이름 없는 상태 발견" 신호(D §E).

---

## 5. 동시성 불변식(U3; 정본 §4.3 문장)

| INV | 문장 | guard(black-box) |
|---|---|---|
| **INV-7 단일 소유** | 어느 시점에도 (i) ws는 최대 하나의 running attempt에 할당되고(`ws.allocated ↔ attempt.reserved`), (ii) checkout에는 최대 하나의 live binding이 있으며 binding은 ledger의 투영(최신 attempt 결속)이고 소유 이전은 attempt 회전(U1)으로만, (iii) attempt 귀속은 `(ws, attempt)`에서 유도되고 payload의 `session_id`·`agent_id`·`cwd`·명령 문자열로 바뀌지 않는다(레코드 수준 정리는 예외) | `test_second_session_on_a_bound_checkout_is_unbound_until_takeover`, `test_takeover_is_an_attempt_rotation_with_a_single_commit_point`(crash 주입: append 전/후), `test_subagent_inherits_parent_binding_and_cannot_bind_elsewhere`, `test_spool_attribution_follows_ws_ownership_not_record_labels`, `test_stale_token_after_takeover_gets_empty_render_and_refused_submit`, (3단계) `test_two_supervisors_never_double_spawn` |
| **INV-8 run 소유 가변 상태 분리** | run A의 ledger·lock·claim·int/task ws·archive·secret·cache는 A만 쓴다. run B의 Decision 입력(ledger B·policy B)은 A의 어떤 동작·손상·lock 점유로도 바뀌지 않으며(INV-1의 따름정리), B의 hook 판정 중 **B 자신의 ws에 대한 허용/거부**는 A의 상태로 바뀌지 않는다. 공유 입력은 열거된다: leader(3축), 설치본·등록 파일, leader `.agent-flow/` 런타임 기록, git 등록부·objects·`info/`, `worktree-create.lock`·`install.lock`, 3단계 port lease | `test_other_run_corruption_never_changes_this_runs_decision`(T8), `test_runtime_root_changes_between_runs_are_within_the_allow_list`, `test_corrupt_run_checkout_stays_protected_in_survey`, `test_other_runs_damage_never_blocks_writes_to_my_own_ws` |
| **INV-9 복구 폐쇄성(2층)** | 모든 `blocked` 사유·§14.1 행·이 제안 §2.5·§3.4·§4.1 상태는 **resume-closed**(Σ′ 안에서 같은 run이 활성 invocation을 잃지 않고 전진) 또는 **abort-only**(고정 열거) 중 하나로 분류되고, 환경 조치는 명시 범주이며, 어느 층에서도 손 편집 단계는 0이다 | recovery matrix 전수(§6.4); `test_every_blocked_reason_is_classified_resume_closed_or_abort_only`; `test_abort_only_set_equals_the_fixed_enumeration`(집합 확장 시 RED) |

보조 guard: `test_post_tool_use_exit_2_is_guidance_not_tool_error`(OMP, 1b), `test_pre_tool_guard_never_blocks_on_its_own_failure`(#203, PreToolUse만), `test_bind_hook_reports_failure_with_exit_2`, `test_leader_with_multiple_active_runs_requires_run_selector`, `test_leader_status_with_two_runs_emits_no_binding_line`, `test_continue_from_a_second_session_computes_the_same_decision_and_grants_no_write_or_render`, `test_takeover_option_requires_unbound_caller_and_explicit_worktree`.

---

## 6. 시험 설계(r1 oracle 정정)

### 6.1 결정적 동시성(`tests/concurrency/`, 실제 프로세스; 실행 시간 상한은 첫 PR 실측 뒤 — D A16)
| ID | 구성 | 단정(r1) | 단계 |
|---|---|---|---|
| T1 spool | ×32 동시, 절단 경로 포함 | 모든 레코드가 **온전 또는 torn으로 집계, 교차 없음**; null `tool_use_id`는 비dedup; sha256 일치 | 1a |
| T2 ledger CAS | `continue` ×16 동시 | 레코드 집합 == "한 번의 continue가 만들 집합"(중복·부분 0), hash chain 유효, **각 출력이 ledger tail 기준 `af next` 재계산과 동일**(같은 Decision 주장 철회) | 1a |
| T3 kill 주입 | `af-io` append 경로의 테스트 seam(`AF_TEST_KILL_BEFORE=<record type>`, `af-core` 접근 0) + 외부 효과 전후 fault point(spawn 직후·rename 사이·merge 직후) | 재시작 후 Decision 동일, 중복·부분 0, 보호 집합 digest 불변 | 1a(continue)·3 |
| T4 tripwire 병렬 | 같은 세션 ×6: (a) 불변 (b) **status 축 편집** (c) 정상 pull | (a)(c) exit 0 ×6; (b) ≥1 exit 2, fixture로 관측 상태 고정 → `leader.observed` 1건, `continue` ×3 동시 뒤 유효 token 1개, `--approve` 뒤 ×6 exit 0 | 1a |
| T5 stamp cache | cold/warm·crash tmp | cold == warm, 손상 폐기, 탐지력 불변 | 1a |
| T6 ws 생성 | int ws M=4 동시 + barrier로 순서 강제 | 유일 경로, leader 무오염, 생성 lock 직렬화 | 1a(int M)·1b(M=4 측정)·3(task N) |
| T7 take-over(U1) | A bind → B `status --worktree int` → B `continue --take-over`; SIGKILL을 append 전/후에 주입; 반복 take-over; bound 세션의 take-over | B unbound + 안내; take-over 뒤 `attempt.reserved{cause: takeover}` 1건, A의 다음 호출 unbound, A의 옛 token render 빈 출력·submit 거부; append 전 kill = 무변화, append 후 kill = 새 attempt 소유·binding은 다음 출력에서; 반복 = attempt+1; bound 호출자 거부 | 1a |
| T8 교차 run | A 손상·int ws 삭제·lock 점유 | B `next` 바이트 동일, B `status` 나열, B **자기 ws 쓰기 허용 불변**, B의 실제 `continue`·hook까지 | 1a |
| T9 selector | leader run 2개 | 무선택 rc 2 + 목록; `status` binding 줄 0; `--run` 전체 UUID만; int ws 안 다른 값 거부 | 1a |
| T10 install | run M개 중 `install` ×4 | 전부 rc 2 쓰기 0; stale claim만 남으면 install 통과 | 1a |
| T11 두 supervisor | `run-tasks` ×2, task 16, barrier | running ≤1, `worker.exited` 중복 0, **exit code 손실 0**, merge 직렬화 | 3 |
| T12 subagent 귀속 | `agent_id` 3종 | binding 1개(부모), actor 보존, 두 번째 binding 불가 | 1a |

### 6.2 C-multi(`evals/multi/`, 수동·`AF_JOB_BUDGET_USD`) — r0 S-M1–S-M9 + r1 정정: S-M1 판정에 `index.lock` 실패 수·staging 혼입 수 추가, `agent_id` ≥2종은 **관측 지표**(필수 아님); S-M2를 "leader 수정 → 승인 → done"(정상화 시험)과 "sibling 오염 미탐지 기록"으로 분리; S-M3 기대 = D-R5; S-M6 gc = U4 확정의 **사후 확인**; S-M7 등록 파일 commit 교환 뒤 `hook_integrity` **0건이 합격 기준**(기록이 아니라 판정, C#13); 반복 n·예산·`inconclusive` 조건 사전등록(Stage A = 1b 뒤 n≥3/시나리오, 예산 사용자 확인 ★).

### 6.3 측정 — r0 그대로(N×M×k, 도구 호출당 p95 < 2s).

### 6.4 recovery matrix(`tests/recovery/`, INV-9 판정기) — 상태 생성기 = §14.1 행 + blocked 사유 enum(29) + §2.5·§3.4·§4.1 + **이름 없는 상태 3종**(stale claim·stale `index.lock`·hook silent) + **조합 상태**(claim 소실+다른 run 활성·take-over+늦은 hook·ledger 손상+디스크 full); 각 상태에 (층, 허용 종단) 사전등록; oracle은 층별 Σ′/Σ만 호출(≤6단계); 작업 보존 검사(int ws HEAD·미커밋 diff); 커버리지 guard.

---

## 7. 롤아웃

### 7.1 1a PR 순서 — **R12 r1 §6.1 표와 동일**(단일 표; 정본 §20). R13 소유분 요약: #2 `ledger-core`(레코드 seed·T2 oracle·T8 fixture) · #4 `install-min`(U2·T10·stale claim 비활성) · #5 `boundary-hooks`(T1·T4·T5·T12·binding 검증 캐시·INV-7(ii)·둘째 세션·bind exit 2) · #7 `start-ws`(T6·T7 **U1**·T9·D-M12·**U4**·D-M4·D-M16 claim 투영·stale claim) · #8 `verify-evidence`(bracket 병렬 무관) · #10 `cost-graph`(host `kind=host` 1건/attempt) · #13 **`multi-work-recovery`**(INV-7·8·9 property·recovery matrix v0·abort-only 열거·T3 seam·ledger 손상 종결 마커; midrun 2 PR과 병렬 가능). 1a 종료 조건(fixture reviewer `done`)은 불변.
### 7.2 1b — T6 M=4 측정·`leader_ff` M≥2·`gc`(binding `.superseded`·receipt 수거; 1a는 누적 무해 명시)·Codex/OMP 세션·하위 스레드 parity(R12)·OMP shim exit-2(#471)·`SubagentStart` render probe·C-multi Stage A.
### 7.3 3단계 — task ws 배타성(INV-7(i) N>1)·T11·M×N×k·port lease(D-M8)·worker Landlock(sibling 폐쇄)·G16·launcher 측 `worker.started`(D-M9)·§7.5 동시성·S-M8·D-M4 강제 모드 재결정(D3).

---

## 8. 대안 비교·기각 — r0 표 그대로 + r1 추가 기각(K-M11): `blocked(attempt_held)`; takeover 티켓·receipt 파일; 승인 token을 bound 세션 출력에만; 새 세대 int ws로 takeover; binding 유효 조건에 projection(hook이 ledger 읽기); "objects와 두 lock뿐" INV-8 문장; abort를 성공으로 세는 INV-9; "같은 Decision" T2 단정.

## 9. 공격면·잔여(r1) — r0 표 그대로 + 행 정정: "동료 tracked 등록 파일" → U2로 소멸; "사용자 `git gc`" → U4로 소멸; "takeover 남용" → U1(옛 세션 진행 중 쓰기 한계 명시; 같은 uid 신뢰 경계); 추가: "같은 ws 동시 쓰기 비보호(1단계)" — 정직 서술, 3단계 fan_out.

---

## 10. 결정 항목(확정; ★ = 사용자 확인 필요, 잠정 기본값 적용)

| # | 항목 | 확정(r1) | 비고 |
|---|---|---|---|
| ★D-M1 | subagent 허용 모델 | 허용·부모 attempt 귀속 + **1단계 쓰기 분담 비보호 명시**(배너·skill 규칙·S-M1 지표) | C#1·D A13 |
| D-M2 | binding 배타성·take-over | INV-7(ii) + **U1**; ThinkRail의 같은 worktree 다중 세션 동시 허용은 결정론·쓰기 경계 부재가 전제라 기각(§3.5 비교 근거) | C#2·#3·#12·D A2·A3·A5 |
| D-M3 | 공유 등록 파일 | **U2**(1a 결정, host 중립) | C#11·D A8 |
| ★D-M4 | leader unbound 세션 쓰기 | 차단 유지(#65) + 출구 3개 문구(§2.2) + idle checkout 경로 = 사용자 `git worktree add` | C#11 |
| D-M5 | commit-graph·`git gc` | **U4**(1a 결정) | D A7 |
| D-M6 | M≥2 `leader_ff: on_done` | 원자 조건 검사(`update-ref` old CAS) + `leader_ff.skipped`; 기본 `never` | C D-M6 |
| D-M7 | recovery matrix·C-multi | INV-9 2층·상태별 허용 종단·작업 보존 oracle·조합 상태·이름 없는 상태 3종; 위치 `tests/recovery/`·`evals/multi/` | C#6·#13·D A1 |
| D-M8 | port 풀 | repo 범위 lease(3단계); INV-8 공유 목록에 명시 | C D-M8 |
| D-M9 | 두 supervisor | CAS + 외부 효과 ledger flock 아래 + launcher 측 `worker.started` + 비부모 unknown 조건; supervisor lease 없음 | C#9(부분)·D A19 |
| D-M10 | `SubagentStart` render | 1b probe(이벤트 존재 `[문서]`) | — |
| ★D-M11 | stale `index.lock`·멈춘 holder | `status` 보고 + 환경 조치 범주; 제거는 사용자 git 동작(Σ′) — 제품 자동 제거 없음 | D A12 |
| D-M12 | leader `status` 다중 run 출력 | binding 줄 없는 목록; `--worktree/--run`에서만 단일 | D A9 |
| D-M13 | 둘째 세션 비-takeover `continue` | 같은 Decision 계산(INV-2); 쓰기·render·guidance 없음 | D A3·C#12 |
| D-M14 | take-over = attempt 회전 | **U1** | D A5 |
| ★D-M15 | 단일 세션의 checkout 이동 | **1단계 미지원** + 안내 문구(에픽 §5) | D A4 |
| ★D-M16 | claim·편집 자산 소실(G24 개정) | claim = 투영(`continue` 멱등 재생성); 편집 자산 소실은 배너 + bundle 사본 계속; `hook_integrity`는 실행 표면만; 재설치는 run 종료 뒤 | D A11·C#7 |
| D-M17 | `leader.observed` cadence·token | 변화 시만 기록(`spec.observed` 동형); token = `(run, report_digest)`, `observation_seq` 기록만 | D A14·A15 |
| D-M18 | 1단계 subagent 비보호 명시 | = D-M1 | D A13 |

---

## 11. 정본 반영 절(적용됨, v2.7)
§0.1(R13) · §3(Worker session 키 `agent_id\|null`; Attempt `cause: takeover`) · §4.2 · §4.3(INV-7~9·INV-4 부기) · §5(레코드 `attempt.reserved{cause}`·`ws.observed`·`leader_ff.skipped`·`worker.exited.spool`·`evidence.command.actor`; token `(run, report_digest)`; 다중 run `status` 출력; `binding_takeover:` 줄; binding 투영) · §6(`continue --take-over --run`·`abort --run`·해소 표 INV-9 층 열; 둘째 세션 규칙; stale claim) · §7.1(binding 검증 캐시·배타성·다중 run·claim 투영·D-M4 문구·ws 생성 규칙(ThinkRail 차용)) · §7.5(`--force` 정리 불채택 재확인) · §28(ThinkRail 처분표) · §7.2(U4·cadence·1단계 subagent 비보호) · §7.3(M 축·spool·stamp cache) · §7.4(`leader_ff` M≥2) · §8.1 · §9(귀속·`late`) · §12(`resolved_by`) · §13(take-over principal) · §14.1(행 추가·G24 개정) · §15(stale claim) · §16 · §17(C-multi) · §18·§18.2(G19·G24 개정·G31·G32) · §19 · §20 · §21 · §27. **AGENTS.md**: 불변식 절에 INV-7·8·9 한 줄씩; "하지 않을 것"에 "subagent별 자동 ws·binding 키에 agent_id·supervisor lease·`unbind`/`repair` 동사를 두지 않는다"는 정본 §8 기각 목록으로 충분해 **추가하지 않음**(호스트 중립 1줄은 R12 공동). R12 접점: payload 정규화·`SubagentStart`·Codex 하위 스레드·OMP shim·hook silent 카드는 R12 소유.

---

## 12. 회귀 원장 처분표(r1; r0 표에서 바뀐 행만)

| 원장 | 처분 | 사유 |
|---|---|---|
| #65·#86 | 유지(비고: 단일 세션 이동은 미지원 명시 — D-M15; `--take-over`는 unbound 호출자만) | D A4(b) 채택 |
| #87·#89 | 유지(비고: 둘째 세션 `continue`는 INV-2로 같은 Decision — 면제의 의미 확장이 아니라 CLI가 세션을 모르는 성질) | D A3·H |
| #100·#103 | 유지(비고: U2 (5) managed 정규화 비교; `hook_integrity`는 실행 표면만 — D-M16) | D A8·H |
| #203 | 유지(비고: exit 0은 PreToolUse 판정기; bind hook 실패 exit 2) | D A20 |
| #216 | 유지(비고: stale claim(ledger tail 종결)은 활성 아님 — 비활성 판정) | D A10 |
| #81 | 유지(비고: take-over는 ledger append가 commit; 전 사망 무변화, 후 사망 새 attempt 소유) | C#3 |
| #165·#169 | 유지(비고: 정상 pull은 tripwire 통과; token = `(run, report_digest)`) | D A14 |
| #124·#140·#226 | 유지(비고: 멈춘 holder는 환경 조치 — PID 회수 없음) | D A12 |
| 신규 GM1 | 원장 없음 — U4로 확정(정본 G19 개정) | |
| 신규 GM2 | 원장 없음 — binding 배타성·take-over(U1) | |
| 신규 GM3 | 원장 없음 — 동료 공유 등록(U2) | |
| 신규 GM4 | 원장 없음 — stale git lock·멈춘 holder(D-M11) | D F |
| 신규 GM5 | 원장 없음 — hook 미적재/침묵 세션(R12 K8 (d)) | D A18 |
| 신규 GM6 | 원장 없음 — 다중 run `status` 출력(D-M12) | D A9 |
| #142·#159 | 유지(비고: ws 생성은 `-b --no-track` + 전체 ref 이름 + `base_oid` 인자; ref 인자 옵션 모양 거부 — ThinkRail 차용, 정본 §7.1) | §3.5 |
| #144 | 변경 그대로(비고: 이름은 ref·디렉터리 양쪽 유일, display name ≠ branch) | §3.5 |
| #152·#116·#136 | 유지(비고: ThinkRail `external` kind "잊을 수는 있으나 변경 안 함"과 같은 방향; 암묵 attach 금지 불변) | §3.5 |

변경 항목 없음(집계 불변). 대응표 비고 `multi r1` 보강: #65·#86·#87·#89·#100·#103·#203·#216·#81·#165·#169·#124·#140·#226·#146·#182·#195·#196·#327·#328·#295·#42·#270·#291·#371.

---

## 13. 미검증·`[추정]`(r1)
- Claude worktree 세션의 main checkout `settings.local.json` hook 로딩(U2 (4) scope — 1a probe, R12 §12); Codex 하위 스레드 `CODEX_THREAD_ID` 상속·`hooks_config_folder_override`; OMP exclude/discovery.
- O_APPEND 단일 write ≤ 4 KiB 원자성(T1은 FS 단정 대신 교차 0 검사).
- `index.lock` stale 판정 휴리스틱(mtime·`worker.turn_*`)의 오탐률 — `status` 보고 전용이라 차단 없음.
- hook survey M 비례 실측·N=32·M=4·k=6 p95; recovery matrix 상태 수(1a ≈ 70 `[추정]`)·CI 시간(첫 PR 실측).
- 사용자 체감: D-M15 미지원이 실제로 얼마나 자주 부딪히는가(C-multi `new_session_redirects`).

---

## 14. 리뷰 지적 처분표

C = `multi-work-r0-gpt6-astra.md`, D = `multi-work-r0-fable51.md`. 검증은 원문 줄(§1.3)·정본 줄.

| 리뷰 | # | sev | 대상 | 처분 | 검증·근거 한 줄 |
|---|---|---|---|---|---|
| C | 1 | critical | 같은 attempt 귀속은 동시 쓰기 충돌을 막지 않음 | **수용(정직 서술)** | 에픽 부록 A staging 혼입 확인. 1단계 비보호 명시(D-M1·R13 문안), 3단계 `fan_out`이 답; "단일 실행자로 모으기"는 skill 규칙(강제 아님) |
| C | 2 | critical | takeover가 실행 중 옛 쓰기를 못 막음 | **부분 수용** | 정본 INV-4 host attempt 부기 확인. 한계 명시(U1), 다음 호출부터 R1·bracket 탐지; 새 세대 ws는 3단계 task ws에서(1단계 int ws는 run당 1개) |
| C | 3 | high | binding 권위·commit 지점 없음 | **수용(U1)** | commit = ledger `attempt.reserved{cause: takeover}`; binding은 attempt 결속 투영; 최초 bind 경쟁도 attempt 결속으로 결정 |
| C | 4 | high | "새 run 생성 불가"가 D-R5를 되돌림 | **수용** | midrun r1 K8·§2.2 확인. S-M3 oracle = 고아 run + status 보고 + run A 불변 |
| C | 5 | critical | INV-9 반례 3(손상 ledger·디스크 full·git lock) | **수용** | §14.1·packaging §5.1 (4) 확인. 종결 마커(INV-6 보존), 환경 조치 범주 명시 제외, D-M11 |
| C | 6 | high | abort·상한 blocked를 성공으로 셈 | **수용** | INV-9 2층 + 상태별 허용 종단·작업 보존·복구 명령 수·새 run 수 |
| C | 7 | high | INV-8이 공유 구조와 모순 | **수용** | 재진술 + 공유 입력 열거; 반례 A는 D-M16으로 소멸, 반례 B는 열거(leader ff는 기록된 HEAD 축 이동) |
| C | 8 | high | sibling 오염은 tree hash로 발견되지 않음 | **수용** | §2.5 "검증된다"고 쓰지 않음; S-M2 분리 |
| C | 9 | high | reserve CAS는 외부 효과를 단일화하지 않음 | **부분 수용(D-M9)** | 외부 효과 ledger flock 아래·launcher 측 `worker.started`; supervisor lease는 두지 않음(§7.3 유지) |
| C | 10 | medium | spool null 키·늦은 기록 | **수용** | null 비dedup·host 키·collect watermark·`late` |
| C | 11 | high | 정상 협업 false block을 출시 후로 미룸 | **수용(U2, 1a)** | + idle checkout 경로·`next_command`는 int ws 이름에 run id 포함 |
| C | 12 | high | `--take-over`의 면제 동치 미증명 | **수용** | 전용 guard(unbound 호출자·`--worktree` 필수·bound/다른 run 거부·반복 멱등); 원장 변경 없음은 GM2 신규로 대체 |
| C | 13 | high | 시험 oracle 오류·완전성 | **수용** | T2·T3·T4·T6·T11·S-M1·S-M6·S-M7·조합 상태·비용 사전등록 정정(§6) |
| C | 14 | high | 1a 전 host probe·3단계 뒤에도 같은 ws 충돌 | **부분 수용** | U1은 receipt 불요라 probe 의존 축소; `settings.local.json` 1a probe 1회; 3단계 도달 = R13 충족 선언 안 함(D-M1) |
| C | 처분표 | — | 11행 반례 | **수용** | §4.1 행별 재처분(binding 단일 commit·승인 snapshot은 `report_digest`·등록 불일치는 D-M16·integrity 복구는 run 종료 뒤·고아 worker launcher 측·receipt 2계약 분리·hook crash는 adapter 시험) |
| D | A1 | critical | INV-9에 `abort` 포함 → 공허 | **수용** | 2층 + 고정 열거 guard |
| D | A2 | critical | take-over 프로토콜 구현 불가(CLI 세션 모름·fact 선행) | **수용(U1 = 대안 (d))** | attempt 회전으로 흡수, 티켓 없음 |
| D | A3 | high | 둘째 세션 `continue`가 run 전진 | **부분 수용(ii)** | D-M13: INV-2 성질로 정의 + guard; (i) hook 요청 기록·(iii) token 제한은 기각(#291 호환·harness drive) |
| D | A4 | high | 단일 세션 이동 미처리 | **수용((b))** | D-M15 ★ 미지원 명시 + 안내 |
| D | A5 | high | takeover가 attempt를 안 돌림 | **수용** | U1 |
| D | A6 | high | INV-8 "objects와 두 lock뿐" 거짓 | **수용** | 재진술·열거·allow-list guard |
| D | A7 | high | commit-graph 자기 유발 차단 | **수용(U4)** | `grafts` 제외·`shallow` 유지(env 면역 없음) |
| D | A8 | high | 동료 등록 파일 false block 1a 결정 | **수용(U2)** | `$CLAUDE_PROJECT_DIR` 상대 등록은 portable opt-in(1b); int ws carry는 scope 선언으로 |
| D | A9 | high | 다중 run `status` 출력 미정의 | **수용(D-M12)** | binding 줄 없는 목록 |
| D | A10 | medium | binding 유효 조건에 projection·stale claim UX | **수용** | 조건 삭제·stale claim 안내·비활성 판정 |
| D | A11 | medium | G24 abort 과잉 | **수용(D-M16 ★)** | claim 투영·편집 자산 배너; 위치 이전(runtime root)은 기각(v1 claim 표면 유지) |
| D | A12 | medium | index.lock·멈춘 holder | **수용(D-M11 ★)** | 환경 조치 범주 |
| D | A13 | medium | 1단계 비보호 결정 항목 부재 | **수용** | D-M1·D-M18 |
| D | A14 | medium | 정상 pull은 tripwire 통과; token k개 | **수용(D-M17)** | `(run, report_digest)` |
| D | A15 | medium | T2 단정 오류 | **수용** | §6.1 |
| D | A16 | medium | T3 seam·2분 상한 | **수용** | `af-io` seam·실측 뒤 상한 |
| D | A17 | medium | 1a 과대 | **부분 수용** | 다중 run selector·T8·T9·T10은 1a 유지(D-R5 고아 run으로 M≥2가 1a에 이미 존재), T6 M=4 측정·gc·leader_ff는 1b |
| D | A18 | medium | hook 설정 스냅샷 | **부분 수용** | 문서는 file watcher 반영 — 스냅샷 주장은 철회; "hook silent" 카드(R12 K8 (d))·GM5 |
| D | A19 | medium | 비부모 observer의 exit code 선점 | **수용** | D-M9 |
| D | A20 | low | bind hook exit 2 | **수용** | §4.1·guard 이름 분리 |
| D | A21 | low | dedup 키 | **수용** | K-M5·INV-7(iii) 예외 |
| D | A22 | low | takeover `authorized_by` 라벨 | **부분 수용** | `authorized_by` 대신 `principal`+`recorded_by`; `session(cli)` 신설은 기각(enum 확장 불요) |
| D | A23 | low | 수치·문구 | **수용** | 29 사유·`.superseded` 누적·UUID 전체 |
| D | H | — | 원장 처분 의견 | **수용** | §12 비고 + GM4–GM6 |
