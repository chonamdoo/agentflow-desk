# R13 제안 — 멀티 작업 내성(multi-work tolerance): 한 세션 안의 병렬 · 여러 세션/run의 동시 실행 · 사람 손 없는 복구 (§0.1·§3·§4.3·§5·§6·§7·§8·§9·§12·§14·§18·§19·§20 보강)

상태: **r0, 적대적 리뷰 전.** 정본 `docs/design/agent-flow-v2-design.md`(v2.6)·`AGENTS.md`·대응표는 바꾸지 않았다. 정본 반영은 r1 채택 뒤 별도 PR. 같은 시점에 다른 agent가 쓰는 정본 v2.6 개정과 R12(multi-host) 제안서와는 접점만 적고(§11) 그쪽 결정을 선점하지 않는다. 번호 체계: 이 제안의 결정은 `D-M<n>`, 공백은 `GM<n>`, 불변식 후보는 INV-7~9(R12가 같은 번호를 쓰면 r1에서 합친다).
입력: 정본 v2.6(§1·§3·§4·§5·§6·§7.1–§7.5·§8·§9·§12·§13·§14·§16·§18.2·§19·§20·§23), 제안 `packaging-install.md` r1(§0.1 hook 병렬 실측·§4.2 launcher·§4.5 hook 5종·§7 1a/1b·§9), `composition-graph.md` r1(§7.2 fan_out/join·§7.3), `midrun-conversation.md` r1(§3.2 주입·§5.5 attempt 처리·§7.2 1a PR 배치), `stage1-gaps-recommendation.md` r2(INV-3′·G21·G22·G24·D15), `AGENTS.md`, 에픽 `docs/epic/origin-agent-flow-468.md`(§2 "실제 오류"·§6·§10·부록 A·B), 원장·이슈·PR 인덱스·guard·hook 원문 `references/v1@b421c977/`(읽기 전용: `ledger.md` worktree-leader-isolation 32건·hooks-host 15건·cleanup-archive 2건·#210·#216·#226·#237·#239·#291·#295·#314·#320–#330·#370–#373·#85; `hooks/worktree-tripwire.py`·`bind-host-worktree.py`·`guard-host-worktree.sh`·`record-command-run.py`; `tests/test_host_write_boundary.py`·`test_worktree_tripwire.py`·`test_worktree_isolation.py`·`test_host_continue_receipt.py`·`test_design_ledger.py`·`test_host_protection_matrix.py`). `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음. v1 코드는 실행·import하지 않았다.

---

## 0. 핵심 결정 (요약)

| # | 결정 | 한 줄 근거 |
|---|---|---|
| K-M1 | **병렬 작업의 제품 단위는 attempt다.** 한 run의 task 병렬은 제어기 `run-tasks`(3단계 `fan_out`)로만 생기고, host native 병렬(Claude subagent·Codex/OMP 하위 스레드·한 턴의 병렬 도구 호출)은 **그 세션이 속한 attempt 안의 병렬**이다 — 같은 ws, 같은 token, 같은 binding. subagent는 새 ws·새 binding·새 run을 만들 수 없다(기존 경계가 이미 막는다: `already bound`·"new run" 거부, `test_host_write_boundary.py:1784,1810`) | R4의 "각 작업은 별도 공간"은 task에만 성립. 세션 내부 분해는 제어기가 볼 수 없으므로 attempt의 일부로 흡수하는 것이 유일하게 결정적 |
| K-M2 | **귀속 키는 `(ws, attempt)`이고 `(session_id, agent_id\|null, cwd)`는 라벨·R1 입력일 뿐이다.** spool·tripwire 힌트·render·cost는 ws 소유(`ws.allocated ↔ attempt.reserved` 1:1)에서 유도하고 payload 문자열로 바뀌지 않는다. `agent_id`는 결측이면 `null`(0·빈 문자열 아님). 정본 §9 "부모 attempt에 귀속하되 `actor.agent_id`를 남긴다"를 일반화 | 호출자가 고를 수 있는 값(cwd·명령 문자열·self-report)으로 판정하지 않는다(#81·#86·#152) |
| K-M3 | **한 checkout에 live binding은 최대 1개**(INV-7). 두 번째 세션은 unbound로 판정돼 그 checkout에 쓸 수 없고 안내에 출구(`af continue --worktree <int> --take-over`)가 있다. takeover는 lifecycle 명령 + ledger fact(`binding.takeover{from, to, authorized_by}`) + binding 파일 교체이며 파일을 손으로 지우는 경로가 없다 | 1단계 worker = bound int ws 단일 세션(INV-4)이므로 같은 checkout에 두 세션이 쓰는 것은 "running attempt 2"와 같다 |
| K-M4 | **binding은 저장된 권위가 아니라 검증되는 캐시다.** 유효 조건 = run 비종결 ∧ claim 존재 ∧ checkout 등록 identity 일치 ∧ 이 checkout의 최신 binding이 이 세션. 불일치는 오류 상태가 아니라 **unbound**이며 다음 lifecycle 출력이 덮어쓴다(stale binding을 지우는 사람 동작 없음; `gc`가 수거) | v1의 "binding·active 표식 잔류"(#81)·"재생성 checkout 거부"(`:1338`) 계열을 상태로 존재하지 않게 |
| K-M5 | **spool은 ws당 1파일·O_APPEND·레코드당 단일 write() ≤ 4 KiB**(초과 argv는 절단 + 전체 sha256), `tool_use_id`로 중복 제거, torn line은 건너뛰고 `spool.torn` 집계(진단). 귀속은 K-M2 | v1 `record-command-run.py` docstring의 O_APPEND 규약 유지 + 레코드 크기 상한 명시 |
| K-M6 | **tripwire exit 2는 "leader가 변했다"의 정지 안내이지 "이 호출이 바꿨다"의 판정이 아니다**(정본 §7.2 "라우팅 힌트" 유지). 병렬 호출·subagent에서 어느 호출이 바꿨는지 tripwire는 알 수 없고 알 필요도 없다 — fact는 `continue`의 `leader.observed` 하나, 재기준선은 `--approve` 하나. stamp cache는 `O_EXCL` tmp + rename, 모양 불일치는 폐기(#167), Decision 입력 아님 | 사후 탐지의 비귀속을 설계로 인정 |
| K-M7 | **같은 저장소의 여러 run은 허용**(동료 여럿·한 사람의 여러 세션). run 사이 공유 상태는 git objects·`worktree-create.lock`·`install.lock`뿐이며 셋 다 run 상태를 담지 않는다(INV-8). leader·int ws·claim·ledger·lock·archive는 run별. 모호성은 암묵 해소하지 않는다: leader에서 활성 run이 2개 이상이면 `continue`·`abort`는 `--run <id>` 필수(없으면 목록 + rc 2), `status`는 전부 나열 | #136 "암묵 selector 금지"·#140 lock 분리·§14.1 "해당 run만 격리" |
| K-M8 | **두 supervisor(`run-tasks`)가 같은 run에 붙어도 lock을 추가하지 않는다.** reserve-then-spawn CAS(§4.2)가 INV-4를 보장하고 진 쪽은 재계산한다. collect는 token fencing으로 멱등 | §7.3 "새 lock은 run ledger 하나" 유지 |
| K-M9 | **복구 폐쇄성(INV-9)**: 모든 `blocked` 사유·§14.1 행·이 제안의 동시성 장애에 대해 복구 경로는 `af` 명령 집합 {`status`, `continue [--approve] [--take-over]`, `abort`, `start --reuse-existing-worktree`, 비활성 시 `install`} + 사용자의 자기 leader git 동작만으로 닫힌다. `.agent-flow/`·runtime root·중앙 ws 루트·`.git/` 아래 파일을 사람이 편집·삭제하는 단계는 **0**. 판정은 recovery matrix harness(§6.4) | 사용자 요구 "status 수동 복구" 소멸 |
| K-M10 | **1a 포함**: INV-7·8·9 guard, spool 원자성·`agent_id`, binding 검증·배타성·takeover, 다중 run `--run` 규칙, 교차 run 격리 guard, recovery matrix v0(1a 사유 집합), tripwire·stamp cache 동시성. **3단계**: task ws 배타성·`run-tasks` N=16/32·M×N hook 측정·port pool repo 범위·worker Landlock·G16. **1b**: Codex/OMP 식별 parity·OMP shim exit-2 매핑(#471)·`gc` 수거 | 1a 수직 경로 PR에 guard를 분산 배치(§7) |
| K-M11 | **기각**: subagent별 자동 ws(암묵 attach, #116·#136), 저장소 전역 lock(#140 퇴행), `unbind`/`repair` 동사(복구 동사는 `continue` 하나, #87), 세션 수준 write 추적 표(#87·#165), clone 기본값(§0.3), hook으로 subagent 금지(판정 불가·교착) | §8 |
| K-M12 | **사용자 확인 필요(D-M)**: subagent 허용 모델(D-M1), binding 배타성·takeover(D-M2), 동료 간 공유되는 hook 등록 파일의 경로 이식성(D-M3, R12·packaging 접점), leader unbound 세션 쓰기 정책(D-M4), 보안 digest 집합의 `commit-graph`와 사용자 `git gc` 양립(D-M5, 정본 G19 개정 여부), 다중 run의 `leader_ff: on_done`(D-M6) | §10 |

---

## 1. 요구·제약

### 1.1 정본 §0.1에 추가할 R13 문안(제안)

| # | 요구 |
|---|---|
| R13 | **멀티 작업 내성.** 한 host 세션 안의 병렬(native subagent·하위 스레드·병렬 도구 호출), 같은 저장소의 여러 세션·여러 run·여러 사용자, 그리고 그 사이에 끼어드는 crash가 run을 깨뜨리거나 사람이 상태 파일을 고치게 만들지 않는다. 병렬 작업의 제품 단위는 attempt(ws 1개 : running attempt ≤ 1)이고 run 사이에 공유되는 상태는 git objects와 생성·설치 lock뿐이며(INV-7·8), 모든 blocked·장애 상태의 복구는 `af` 명령만으로 닫힌다(INV-9). 결정적 동시성 테스트(N 프로세스 동시 hook·spool·lock·CAS, kill 주입)와 host 수준 시나리오(C-multi)로 "수동 복구 0"을 판정한다 |

### 1.2 정본이 이미 정한 것(전제, 변경 불가)
- 단일 writer·ledger CAS(`append(expected_prev_hash)`)·run별 flock(inode 결속, PID 회수 금지 #124·#140)·INV-1~6(§1·§4.3·§5).
- 활성 run의 claim은 **integration ws 1개**에만 있고 task ws는 unbound(§7.1). 1단계 worker = bound int ws 단일 세션, 3단계 worker = 제어기 spawn(`claude -p`), token은 env.
- hook은 fact를 만들지 않는다. spool은 `<ws>/.agent-flow-scratch/commands.jsonl`(untrusted), 판정기 예외는 exit 0(#203), 복구 명령은 모든 blocked에서 통과(#87·#89). 사전 차단 2규칙·lifecycle 면제 4동사 불변(#165·#215).
- INV-3′: v2 프로세스는 leader 보호 집합에 쓰지 않고, 사용자의 leader 변화는 3축으로 분류한다. tripwire exit 2는 라우팅 힌트, fact는 `continue`(§7.2).
- 1단계 worker에 OS 강제 없음(D15 잠정). reviewer·verify만 Landlock. 3단계 worker Landlock.
- `status`는 쓰기 0(G7). `blocked`는 핸들러가 매번 돌려주는 결과(§6). 새 lock은 ledger 하나(§7.3).
- 통합은 제어기가 int ws에서 위상 순서로, 충돌 task는 `gen+1` 새 ws(§7.4). join은 all뿐(composition r1 §7.2).
- 비용 ledger: host 세션 worker는 `kind=host, usd=null` 결측(§16.2).

### 1.3 v1 사실(원장·이슈·hook·guard 원문)
- **binding**: 세션 ↔ checkout 결속은 lifecycle 명령의 PostToolUse 출력(`status_json`/`next_command: … --worktree <name>`)에서만 생긴다(`bind-host-worktree.py`, `test_host_write_boundary.py:1891` — status_json이 잘려도 줄에서 bind). bound 세션은 자기 checkout + runtime에만 쓰고(`:199`), 다른 checkout으로 옮겨 bind할 수 없으며(`:1810` "already bound"), 새 run·다른 root lifecycle을 막는다(`:1784`). unbound 세션은 활성 run이 있으면 leader·활성 ws에 쓸 수 없고(`:1443` "not bound to an active worktree") 자기가 선 **idle checkout** 하나만 쓸 수 있다(`:2222`). 같은 경로를 raw git으로 다시 만든 checkout은 bind 거부(`:1338`). 세 host 모두 binding을 기록한다(`test_host_protection_matrix.py:239`).
- **tripwire**: bound 세션의 명령마다 `binding.leader_snapshot`과 leader를 비교한다. **다른 worktree는 보지 않는다**(`hooks/worktree-tripwire.py:68-69` 주석, `test_worktree_tripwire.py:386` "못 잡는 것을 적어 둔다"). binding이 없으면 침묵(`:274`). 판정기 자체가 죽으면 exit 0(`guard-host-worktree.sh:54-57`). stamp cache는 탐지력을 줄이지 않고(`test_worktree_isolation.py:2628-2857`) 형식·device 불일치면 폐기(#167).
- **spool**: `record-command-run.py`는 "O_APPEND 쓰기라 병렬 agent가 서로의 기록을 덮지 않는다"고 적고(docstring), leader `.agent-flow/commands-run.jsonl` **한 파일**에 모든 세션이 쓴다. exit code 미수신은 `null`(#196).
- **lock·lease**: `worktree-create.lock`(repo) + checkout별 inode lease + run별 journal(#124·#140·#226). 병렬 생성 N=16 ×2 burst에서 leader 무오염(`test_worktree_isolation.py:674`). provider lease는 capacity로 직렬화(`:2425`). 동시 manual SPEC 승인은 모두 보존(`test_design_ledger.py:420`, #210). 병렬 `continue` 세션은 각자 receipt를 받는다(`test_host_continue_receipt.py:444`, #327).
- **사용자가 수동 복구하던 계열**(§4.1 표의 원천): run 시작 실패 뒤 binding·active 잔류(#81), leader baseline이 stale해져 "풀 수 있는 명령이 없음"(#165·#89), mutation boundary 마커 데드락(#88·#89), 중복 worktree·암묵 attach(#116·#136), manifest 부분 쓰기(#312→#323), cursor 오판·drift cursor(#237·#239·#180·#224), cleanup archive 데드락·abort 재생(#211·#293), lock 경로 fallback·stale lease(#124·#140·#226), tripwire가 다른 worktree 변경·형제 로그로 영구 차단(#146·#182), hook 자체 crash로 셸 차단(#203·`record-command-run.py` docstring의 사고 기록), OMP가 저장된 쓰기를 실패로 보고(#467·#471), hook 미등록 tool 이름으로 침묵(#195).
- **에픽 §2 "실제 오류"**: "병렬 요청에서 unbound session이 보호된 worktree를 참조해 차단된 사용자 보고" — 당시 payload·세션 로그가 없어 원인(연결 누락·훅 실패·다른 작업 접근)을 확정하지 못했다. 부록 A: 같은 checkout에서 두 작업자가 staging하면 A의 commit에 B의 파일이 섞이고, linked worktree에서 다른 worktree의 branch ref를 바꿀 수 있다(worktree는 OS 격리가 아니다).
- **host 사실(packaging r1 §0.1)**: Claude Code는 같은 이벤트의 hook을 **병렬**로 띄운다; `${CLAUDE_PROJECT_DIR}`는 worktree 세션에서도 main checkout. hook 모양 Rust k=6 13.7ms. Claude subagent(Task) 도구 호출의 hook payload는 부모와 같은 `session_id`에 `agent_id`가 붙는다 `[추정: 정본 §9가 전제, M2 probe 필요]`. Codex는 `CODEX_THREAD_ID`(#327), 하위 스레드 식별은 미확인 `[추정]`.

### 1.4 AGENTS.md "하지 않을 것"과의 대조
- 사전 차단 2규칙·write-target 표 금지 → 이 제안은 세션·subagent 수준의 쓰기 추적 표를 만들지 않는다(K-M11). subagent 귀속은 hook 판정이 아니라 ws 소유에서 유도(K-M2).
- lifecycle 면제 확장 금지 → `--take-over`는 `continue`의 옵션이지 새 동사가 아니다. `unbind`·`repair` 동사 없음. `--run <id>`는 checkout 지정 옵션으로 분류(`test_cli_options_that_could_name_a_checkout_are_classified`, linked worktree 안 거부).
- 손상을 빈 상태로 읽지 않음 → 손상된 run의 int ws는 **보호 집합에 남는다**(쓰기 허용으로 강등 금지, §3.3).
- 자기 신고를 완료 증거로 쓰지 않음 → `agent_id`·spool은 라벨·진단(K-M2·K-M5).

---

## 2. 겹 1 — 한 host 세션 안의 병렬

### 2.1 v1 실패 사례 → 근본 원인 분류

| 증상(사용자 경험·원장) | v1 메커니즘 | 원인 부류 |
|---|---|---|
| 병렬 요청 중 "unbound session이 보호된 worktree 참조"로 차단(에픽 §2) | binding은 session_id 단위. subagent·새 터미널·host 재시작으로 session_id가 바뀌면 unbound → 활성 ws·leader 전부 차단(`:1443`). 안내에 출구가 "안내된 worktree에서 status/continue"뿐 | **A 식별 혼선**: 누가 썼는가의 근거가 session_id·cwd·명령 문자열 셋에 흩어짐 |
| 한 세션이 두 worktree를 오가며 작업 → 두 번째 bind 거부(`already bound`), `cd`/`git -C`로 leader 복귀 형태 차단(#169) | binding은 옮길 수 없고(`:1810`) 경계 기준은 cwd가 아니다(#86). 설계상 옳지만 사용자는 "worktree 설정이 잘못됐다"로 경험 | A + **C 저장 상태**: 바뀐 의도를 반영할 명령이 없어 binding 파일을 지움 |
| tripwire가 다른 worktree의 변경·형제 checkout 로그로 이 세션을 막음 | #146 전: tripwire가 sibling을 봄. #182 전: 형제 로그가 "관측 가능"을 만듦 | **B 사후 탐지의 비귀속**: 변경이 이 명령에서 왔는지 가릴 수 없는데 차단 판정에 씀 |
| 병렬 도구 호출 중 한 호출의 leader 변화(사용자 pull 등)에 다른 호출의 tripwire가 exit 2 → 세션 전체 정지 | snapshot은 bind 시점 고정, 재기준선은 사람 승인만(#169) | B + C |
| hook 자체 crash로 셸이 통째로 막힘; OMP가 저장된 쓰기를 실패로 보고(#467) | PreToolUse에 관측 hook을 달던 시절의 사고(`record-command-run.py` docstring), OMP exit 2 → isError 매핑(#471) | **E hook 실패의 의미 과잉**: 판정기 상태가 사용자 도구의 결과가 됨 |
| 병렬 agent의 명령 기록이 한 파일에 섞임; stamp cache 경쟁 | leader 공용 `commands-run.jsonl`, 캐시 파일 쓰기 비원자 `[추정]` | **D 공유 append 표면** |
| 같은 checkout에서 두 작업자 staging → 커밋 섞임(부록 A) | git index는 checkout당 하나 | 구조적(worktree ≠ OS 격리) |

### 2.2 허용/금지/격리 모델(결정, K-M1·K-M2)

**세션 종류 × 쓰기 표면** — 전부 기존 규칙의 조합이며 새 규칙은 "subagent는 부모와 같은 셀"뿐이다.

| 세션 | leader | 자기 bound/할당 ws | 다른 활성 ws | 제어기 소유(runtime root·임시 checkout·`<common>/agent-flow/kit`) | lifecycle 명령 |
|---|---|---|---|---|---|
| 1단계 bound host 세션(int ws) | R1 리터럴 + tripwire(사후, leader만) | 허용 | R1 리터럴(등록 checkout) | R1 리터럴 | 자기 run만; `start` 거부(bound) |
| 그 세션의 native subagent / 병렬 호출 | **부모와 동일**(같은 session_id → 같은 binding) | 허용(부모 attempt의 일부) | 동일 | 동일 | 동일 — `af start`·다른 `--worktree`는 bound 거부 |
| 3단계 task worker(`claude -p`, unbound, token env) | unbound 규칙(등록 checkout 전체 보호) + Landlock | 허용(sandbox) | 거부 | 거부 | 자기 run만(`render`·`plan submit` 등 일반 명령), `abort`는 attempt cancel(#371) |
| task worker의 subagent | 동일(env·sandbox 상속) | 허용 | 거부 | 거부 | 동일 |
| reviewer subprocess | Landlock read-only | 없음(detached checkout 읽기) | 거부 | 거부 | 없음(token 없음 → render 빈 출력 #232) |
| 사용자의 두 번째 unbound 세션(leader에 선) | **차단**(v1 #65 유지, D-M4) — 안내에 출구 3개: 이 run에 bind / `af start`로 새 run / 무관한 작업은 자기 idle checkout | — | 거부 | 거부 | 허용(binding 수립) |

- **허용하는 것**: native subagent·병렬 도구 호출은 금지하지 않는다. 금지하면 판정 불가(`agent_id` 결측 host)와 교착(subagent가 `continue`를 부르는 경로)만 남는다. 대신 **분해의 제품 단위를 attempt로 못 박는다**: 같은 checkout 안 subagent 간 파일·index 충돌은 attempt 내부 문제이고 제품은 분리하지 않는다(부록 A의 staging 섞임은 "한 attempt의 `evidence.tree`가 합집합을 본다"로 흡수; 턴 단위 tree hash는 §23 기각 사유 그대로). 분리를 원하면 plan의 task로 올려 `run-tasks`(3단계)가 ws를 준다. **1단계 `max_tasks: 1`에서는 subagent가 병렬의 전부이며 그것은 "한 attempt의 도구 호출 병렬"로만 인정된다.**
- **금지하는 것**: subagent·하위 스레드가 (i) 다른 checkout에 bind, (ii) 새 run `start`, (iii) 다른 run의 `continue`/`plan submit`/recorder 호출, (iv) 제어기 소유 경로 쓰기. 전부 기존 경계가 막고(`:1784`·`:1810`·`cli._foreign_checkout_target`·R1 리터럴) 새 hook 규칙이 없다. 1단계에는 OS 강제가 없으므로 동적 경로·symlink 경유는 leader만 tripwire로 사후 탐지(D15 잔여, 정직 서술).
- **격리하는 것**: 귀속 키는 `(ws, attempt)`. ws는 한 시점에 하나의 running attempt에만 할당되므로(INV-4 + `ws.allocated`), 그 ws의 spool·tree hash·turn 창은 그 attempt의 것이다. `session_id`·`agent_id`는 spool 레코드와 `evidence.command.actor`의 **라벨**이고 Decision 입력이 아니다(INV-1). `cwd`는 R1·보호 브랜치 판정 입력(#81·#169)일 뿐 귀속 근거가 아니다(#86).

### 2.3 hook payload의 식별·귀속 규칙
- **payload 필드**: `session_id`(필수 — 없으면 bind·tripwire 침묵, v1 `worktree-tripwire.py:49-52` 유지), `agent_id`(선택 — 없으면 `null`), `tool_use_id`(선택 — spool 중복 제거 키; 없으면 `null`), `cwd`(선언값, R1 입력), `hook_event_name`. 키 이름의 host별 별칭(`sessionId`·`CODEX_THREAD_ID` env·OMP session)은 R12 multi-host 제안의 capability 표에 맡기고 여기서는 **정규화 결과만** 쓴다(`host_session_key = (host, session_id)`, `host_agent_key = agent_id|null`).
- **binding 조회**: `host_session_key`로만. `agent_id`는 조회 키가 아니다 → subagent는 부모 binding을 **상속**한다(새 binding 생성 경로는 lifecycle 출력뿐이고 부모가 bound면 `already bound`로 거부되므로 "subagent가 다른 checkout에 bind"는 구조적으로 불가). `agent_id`를 binding 키에 넣는 안은 기각(§8 — subagent마다 unbound가 되어 에픽 §2의 사고 재현).
- **spool 레코드**(K-M5): `{argv|argv_truncated, argv_sha256, cwd, exit_code|null, started, ended, host, session_id, agent_id|null, tool_use_id|null, attempt_hint: token_digest|null}`. `attempt_hint`는 env에 token이 있는 3단계 worker에서만 채워지는 **힌트**이고, 제어기는 **ws 소유**로 attempt를 결정한 뒤 힌트가 다르면 `evidence.command.flags += [attempt_hint_mismatch]`(진단; gate 아님). 1단계 host 세션은 힌트 없음(`null`).
- **`evidence.command.actor`** = `{kind: worker|host, session, agent_id|null}`. `af cost --by agent`는 두지 않는다(host 세션 usage는 결측 `null`이라 agent별 분모가 없음, §16.2).
- **tripwire**: `host_session_key`의 binding snapshot과 leader 비교. 병렬 호출 k개가 동시에 돌면 같은 변화를 k번 보고 k번 exit 2 — 의미는 "정지 안내 ×k"이고 fact는 다음 `continue`의 `leader.observed` 1건(K-M6). `continue --approve`가 snapshot을 재캡처하면 k개 호출 모두 다음 호출부터 통과. tripwire는 자기 호출 안의 쓰기를 다른 호출의 쓰기와 구분하지 않으며 구분하려 하지 않는다(B를 설계로 인정).
- **render 주입 대상**: `render(ledger, task)`는 env의 attempt token으로만 열린다(#232·#344). subagent는 부모 env를 상속하므로 같은 attempt의 render를 받고, reviewer·사용자의 다른 세션은 token이 없어 빈 출력. `SessionStart`·`PreCompact` 외에 Claude `SubagentStart` 이벤트에 `session-render`를 다는지는 1b capability probe 항목(§7, `[추정]`). `prompt-context`(midrun r1)는 `guidance_eligible` bound 세션에만 — subagent는 상속.

### 2.4 공유 append 표면의 동시성(K-M5·K-M6)
- **spool**: ws당 1파일, `O_APPEND|O_CLOEXEC`, 레코드 = JSON 한 줄 + `\n`을 **단일 `write()`** 로, 길이 ≤ 4096 B(argv 절단 + `argv_sha256`; 로컬 FS에서 O_APPEND 단일 write는 원자 `[추정: NFS·FUSE 제외 — 그 경우 torn line 허용]`). v1 `record-command-run.py`가 leader 공용 한 파일에 쓰던 것을 ws별로 나누는 것이 #182("형제 checkout 로그가 이 세션을 관측 가능으로 만들어 영구 차단") 재발을 막는 구조다. collect는 (1) 마지막 줄이 `\n`으로 끝나지 않으면 torn, (2) JSON 파싱 실패 줄은 torn, (3) `(session_id, tool_use_id)` 중복은 첫 것만 — `worker.exited.spool = {records, torn, dup}`에 집계. torn·dup은 Decision에 영향 없음(`evidence.command`는 gate 입력이 아님).
- **stamp cache**(tripwire 성능 캐시, leader `.agent-flow/` 런타임 기록 경로): 쓰기는 `O_EXCL` tmp + `rename`, 읽기는 format version·device·모양 검사(#167) 실패 시 폐기 후 cold sweep. 병렬 tripwire k개가 동시에 쓰면 last-writer-wins — 내용이 파일 stamp에서 유도되므로 멱등. `test_cold_and_warm_sweeps_produce_the_same_snapshot`을 "k=6 동시"로 확장.
- **binding 파일**: `O_EXCL` tmp + rename. 같은 세션의 병렬 lifecycle 출력 2개가 동시에 bind하면 둘 다 같은 `(run, checkout)`이어야 한다(아니면 둘 다 `already bound` 거부) — 내용 동일 → 멱등.
- **Codex continue receipt**(#327, 1b): 요청 파일은 `(thread, tool_call)` 키라 병렬 세션이 섞이지 않는다(`test_host_continue_receipt.py:444`). 만료 요청은 `gc`가 수거.

### 2.5 남는 위험·탐지·자동 복구(겹 1)

| 위험 | 탐지 | 복구(사람 손 없음) |
|---|---|---|
| 1단계 subagent가 동적 경로로 leader에 씀(OS 강제 없음) | tripwire(사후, leader만) → exit 2 안내; `continue` 관측 → status 축 `blocked(leader_status_drift)` | `continue --approve <token>` 또는 사용자 leader 복원 → `continue` |
| subagent가 다른 활성 ws(다른 run의 int ws)에 동적 경로로 씀 | **없음**(sibling 사후 탐지 없음, v1과 같음 — 정직 서술) → 그 run의 `evidence.tree`·verify bracket이 다른 sha를 볼 뿐 | 3단계 sandbox가 닫는다. 1단계는 D15 배너 |
| `agent_id` 위조·결측 | 라벨이라 판정 무영향 | — |
| spool torn·dup | collect 집계 | 없음(진단) |
| 병렬 호출 중 사용자 pull → tripwire ×k | k번 안내 | `continue` 1회가 관측·분류(HEAD 축 (a)–(d) 통과면 blocked 아님) |
| 같은 세션의 `continue` ×2(subagent 둘이 동시에) | ledger CAS: 하나만 append, 다른 하나는 재계산(INV-2) → 같은 Decision 출력 | 없음 |
| OMP exit 2 → isError(#467) | 0단계 v1 버그 #471; v2 OMP shim(1b)은 exit 2를 메시지로만 매핑 | guard `test_post_tool_use_exit_2_is_guidance_not_tool_error` |

---

## 3. 겹 2 — 여러 세션·여러 run의 동시 실행

### 3.1 v1 실패 사례 → 원인

| 사례 | 원장 | 원인 |
|---|---|---|
| lock 경로 fallback으로 상호배제 소멸; PID 회수로 stale lease 오판 | #124·#140·#226 | 식별이 경로·PID 같은 재사용 가능한 값 |
| 두 run이 같은 이름의 worktree를 만들거나 암묵 attach | #116·#136·#144 | 이름이 task 문구 slug라 충돌·추측 |
| 다른 run의 손상(index 파싱 실패)이 전체 survey를 막음 | §14.1 행, 2라운드 F11 | 공유 index를 권위로 읽음 |
| 활성 run 중 install → hook·launcher 교체로 진행 중 run의 입력이 바뀜 | #216·#226·#368 | 공유 실행 표면 |
| 형제 checkout 로그로 이 세션이 영구 차단 | #182 | 공유 append 표면 + 관측 기반 차단 |
| cleanup이 다른 checkout의 provider lease 때문에 진입 못 함 / archive 봉인 데드락 | #140·#211·#293 | 교차 run 의존 |

### 3.2 구조적 결정(K-M7·K-M8)
- **run 식별·배치**: `run_id` UUIDv7, int ws `int-<run_id>`, task ws `t-<run_id>-<task_id>-<gen>`(#144 변경 유지) → 이름 충돌 없음. 중앙 루트 `<state root>/worktrees/<repo_id>/`는 repo별이고 run별 하위 이름이 유일. ledger·lock·archive·임시 checkout은 `runs/<run_id>/` 아래. **run 사이에 공유되는 것**은 git objects(원자 write, 모든 v2 프로세스 `gc.auto=0`), `worktree-create.lock`(생성 직렬화, #140 구조 그대로), `install.lock`(설치 ↔ 활성 run 상호배제)뿐이며 셋 다 run 상태를 담지 않는다(INV-8).
- **활성 run 판정**: durable = ledger tail 비종결(§15), 표면 = int ws claim(§7.1). hook survey는 claim만 읽고(빠름) claim 수 M에 비례한다 — 정본 §7.3 "N에 비례하지 않는다"는 task 수 N에 대한 말이고 **동시 run 수 M에는 비례**한다(측정 §6.3). stale claim(abort가 ledger append 뒤 claim 제거 전에 죽음)은 survey가 **활성으로 보호**하고(fail-closed) 다음 `abort` 재실행이 멱등 제거(#211 단조).
- **모호성 비해소**: leader에서 `continue`·`abort`·`verify-done`·`render`는 활성 run이 2개 이상이면 `--run <id>` 필수 → 없으면 run 목록(id·phase·int ws 경로·bound 세션 유무) + rc 2. `status`는 전부 나열(읽기 전용). int ws 안에서는 그 run으로 고정(`--run` 다른 값은 `_foreign_checkout_target` 거부). harness `select_checkout`은 run 1개 전제라 영향 없음.
- **binding 배타성(INV-7, K-M3)**: 한 checkout의 live binding ≤ 1. 둘째 세션은 unbound 판정 + 안내 "`int-<run>`은 세션 `<id>`(bind `<ts>`)에 결속됨 — 이어받으려면 `af continue --worktree int-<run> --take-over`". takeover = `continue`가 `binding.takeover{from_session, to_session, authorized_by: human(cli)|harness, recorded_by}` fact를 append하고 **한 번 쓰는 `binding_takeover: <nonce>` 줄**을 출력 → bind hook이 nonce를 runtime 기록 경로의 receipt와 대조(#327 receipt와 같은 모양 `[추정]`)해 새 binding을 쓰고 옛 binding을 `.superseded`로 교체. 옛 세션은 다음 호출부터 unbound(쓰기 차단 + 같은 안내). 자동 takeover(세션 liveness 추정)는 두지 않는다 — host session의 생존은 검증할 수 없고(pid 없음) 추정 회수는 #140·#226이 금지한 PID 회수의 세션판이다.
- **binding 검증 캐시(K-M4)**: 유효 = run 비종결(projection) ∧ claim 존재 ∧ checkout 등록 identity 일치(#140) ∧ 이 checkout의 최신 binding이 이 세션. 하나라도 깨지면 **unbound로 판정**하고(오류·blocked 아님) 다음 lifecycle 출력이 덮어쓴다. `gc`가 종결 run의 binding·receipt를 수거(1b). "binding 파일을 지워야 풀리는 상태"는 존재하지 않는다.
- **두 supervisor**(K-M8): `run-tasks` 둘이 같은 run에 붙으면 `attempt.reserved` CAS가 한 쪽만 통과시키고 진 쪽은 `next()` 재계산 → 같은 task를 두 번 spawn하지 않는다(INV-4). collect는 `(pid, start_time, token)` fencing으로 멱등(`worker.exited` 중복 append는 CAS가 거부). 새 lock 없음(§7.3).
- **다중 run과 leader**: 모든 run이 leader를 읽기 전용으로 공유. 사용자가 leader를 편집하면 **M개 run 전부** status 축 drift → run마다 ack(token은 run별). 이것은 공유의 대가이고 설계는 숨기지 않는다 — 안내는 "leader 작업은 run 밖 checkout에서"(D-M4). `leader_ff: on_done`은 M ≥ 2에서 ff 가능 조건(leader HEAD == 그 run의 `integration_base_oid`이고 다른 run 커밋 미포함)을 만족할 때만 수행하고 아니면 `leader_ff.skipped{reason}` fact(run은 이미 DONE, blocked 아님) — D-M6.
- **install**: 활성 run이 하나라도 있으면 차단(#216, 예외 없음). 동료·다중 run에서 업그레이드 창이 좁아지는 비용은 수용하고 `status`가 "활성 run M개 — install 불가" 목록을 보여준다. 공유 root 금지(§16)라 동료의 설치본이 내 run을 바꾸지 못한다.
- **동료 여럿(다른 머신, 같은 remote)**: 공유 상태는 git remote·PR뿐. run ref `refs/heads/af/<run>/**`·`int-<run>`은 run_id로 유일. **접점 GM3**: Claude 등록 파일 `.claude/settings.json`은 흔히 tracked인데 등록 명령이 머신별 절대 경로(`<common>/agent-flow/kit/bin/af`, packaging r1 §4.2)면 동료의 commit이 내 kit.json 기록과 달라져 `blocked(hook_integrity)`(#100·#103 "기록과 다르면 위반")가 **정상 협업에서** 난다. 선택지는 D-M3(untracked `settings.local.json` / `"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af` 상대 등록 + realpath·digest 검증 — `${CLAUDE_PROJECT_DIR}`는 worktree 세션에서도 main checkout(packaging §0.1)이라 int ws 세션에서도 leader symlink를 가리킨다 / 현행 유지 + 진단). R12·packaging 소유와 합의.
- **같은 머신, 같은 사용자, 세션 여럿**: 세션마다 run 하나(K-M3). 두 번째 세션이 leader에서 무관한 작업을 하려면 (a) `af start`로 새 run, (b) 자기 idle checkout(`git worktree add`, unbound 규칙이 그 checkout만 허용 `:2222`), (c) 기존 run에 bind. leader 직접 편집은 차단(D-M4).

### 3.3 다른 run의 손상이 전파되지 않음(§14.1 구체화)
- **격리 단위**: ledger·lock·claim·int ws·archive·임시 checkout·port 풀(3단계, repo 범위 lease로 변경 — D-M8)·cost. run A의 `ledger_corrupt`·`schema_ahead`·`claim_missing`·`hook_integrity`(A의 int ws 등록 파일 P17)는 A만 blocked.
- **공유 index 비권위**: hook index·survey 캐시는 `ledger watermark`로 stale 판정(§7.3) — A의 캐시 손상은 A를 **보호 상태로 유지**하면서(쓰기 허용으로 강등 금지, #126·#129) 나머지는 전수 survey. 손상된 run의 checkout은 "모르는 checkout"이지 "쓰기 가능한 checkout"이 아니다.
- **교차 run 명령 금지**: int ws A에서 `--run B`·`--worktree int-B`는 `_foreign_checkout_target` 거부(#116·#136·#370). leader에서만 run 선택 가능(§3.2).
- **cleanup**: §7.5 계약이 run별 int 브랜치 OID 증명이라 다른 run의 leader·lease에 의존하지 않는다(#140 "생성이 정리를 막지 않음" + #211). A의 archive 실패는 A 보존.
- **guard(INV-8)**: `test_other_run_corruption_never_changes_this_runs_decision` — run A ledger를 임의 바이트로 손상·A의 int ws를 삭제·A의 lock을 점유한 세 fixture에서 run B의 `af next --ledger --policy` 출력 바이트가 손상 전과 동일하고, B의 `status`는 A를 `ledger_corrupt|claim_missing|lock_held`로만 나열한다.

### 3.4 남는 위험(겹 2)

| 위험 | 탐지 | 복구 |
|---|---|---|
| 사용자의 leader `git gc`가 `objects/info/commit-graph`를 다시 써 보안 digest 축이 바뀜 → 활성 run 전부 `blocked(repo_metadata_tampered)`(승인 불가) | 관측 | 현행 정본으로는 `abort`뿐 — **GM1(D-M5)**: 제어기는 `core.commitGraph=false`·`GIT_NO_REPLACE_OBJECTS`·`GIT_GRAFT_FILE`로 이미 면역이므로 commit-graph를 digest 집합에서 빼거나 관측 축(기록만)으로 강등할지 정본 G19 개정 여부를 결정 |
| 동료의 tracked `.claude/settings.json` 변경 → 내 `hook_integrity` | 관측 | D-M3 전까지 `abort` → `install` → `start --reuse-existing-worktree`(G24 경로) |
| M개 run의 tripwire가 매 호출 leader sweep → p95 초과 | §6.3 측정 | `tracked-only`·stamp cache; 상한 초과는 배너(차단 아님) |
| 두 run이 같은 포트·DB schema | 3단계 task manifest `resources` | port 풀 repo 범위(D-M8) |
| 디스크 상한을 run마다 따로 셈 | `policy.min_free_disk_gb`는 ws 할당 시 생성 lock 아래에서 **실제 free**로 판정 | ready task 대기(blocked 아님) |

---

## 4. 겹 3 — 복구가 사람 손을 타지 않는다

### 4.1 v1 수동 복구 계열 → v2 처분

| 계열 | v1 증상(원장) | v1에서 사람이 한 일 | v2 처분 | 유형 |
|---|---|---|---|---|
| binding 잔류·오염 | run 시작 실패 뒤 binding·active 잔류(#81); 재생성 checkout bind 거부(`:1338`); 세션 교체로 unbound(에픽 §2) | binding 파일 삭제, worktree 재생성 | binding = 검증 캐시(K-M4) + 배타성·takeover(K-M3); `start` 실패 시 run·claim·ws·binding 잔류 0(#81 유지) | **상태 존재 불가** |
| stale leader baseline | 정상 pull 뒤 영구 blocked(#89); 풀 명령 없음(#165) | `reset --hard`, 새 run | INV-3′ 3축: HEAD 축 (a)–(d) 통과면 blocked 아님, status 축은 `continue --approve`, ack가 binding snapshot 재캡처(G2 D6) | **결정적 복구(`continue`)** |
| worktree 등록·상태 불일치 | 중복 worktree(#116), 암묵 attach(#136), manifest 부분 쓰기(#312→#323), legacy 빈 폴더(#218), raw git 재생성(`:1338`) | `git worktree remove/prune`, manifest 손수 수정 | ws 식별 = 등록 경로 + inode(#140); `continue` 관측이 `ws.observed{state: present\|absent\|replaced}` 기록 → absent는 멱등 재생성(§14.1), replaced(task ws)는 `task.failed(cause: ws_replaced)` → attempt+1·gen+1 새 ws(옛 경로 보존), replaced(int ws)는 claim 부재 → `blocked(claim_missing)` → G24 경로(`abort` → `start --reuse-existing-worktree`) | 결정적 복구 |
| cursor·marker | pre-entry를 terminal로 오판(#237·#239), drift cursor(#180·#224), 낡은 전이 커밋(#210), `required_markers` | run 파일 수정, 새 run | v2에 cursor·marker 없음: 상태 = 활성 invocation 라벨, 전이 = `edge.taken` 1건, `blocked`는 재계산(§4.1·§6) | 상태 존재 불가 |
| stale lease·lock | lock 경로 fallback(#124), PID 회수(#140·#226), cleanup archive 데드락(#211) | lock 파일 삭제, pid 파일 수정 | flock은 커널이 프로세스 종료 시 해제, inode 결속, PID 회수 금지, `install.lock` unlink 금지 → "stale lease"라는 상태가 없다. `worker.started{pid,start_time}` 생존은 `(pid,start_time)` 일치로만(§6) | 상태 존재 불가 |
| hook integrity·stamp cache | 기록 불일치(#100·#103), 캐시 형식 불일치(#167) | hook 파일 복원, 캐시 삭제 | `blocked(hook_integrity)` + 복구 명령 통과; 캐시는 폐기·cold sweep; 복원은 `abort` → `install`(활성 run 중 install 예외 없음, G24) | 결정적 복구(명령) |
| `.agent-flow/`·claim 소실 | `git clean -fdx` | 재설치 + 상태 복원 시도 | G24: ledger는 runtime root라 보존; `abort` → `install` → `start --reuse-existing-worktree` | 결정적 복구 |
| install 중단 | journal 미완료 | 파일 정리 | `install` 재실행이 같은 세대 재개(§14.1·#226) | 결정적 복구 |
| 고아 worker | timeout 뒤 옛 worker가 계속 씀(moru-core 반례) | `kill` | token 폐기 + pgid 종료 + `continue` 관측이 고아 종료(§6) | 결정적 복구 |
| Codex receipt 잔류 | 만료 요청 파일(#327) | 파일 삭제 | 만료는 무시, `gc` 수거(1b) | 상태 무해 |
| hook crash로 셸 차단 | #203·docstring 사고 | hook 비활성화 | 판정기 예외 exit 0(#203), 관측 hook은 PostToolUse만(#103), OMP exit 2 = 메시지(#471) | 상태 존재 불가 |

### 4.2 "존재할 수 없는 상태"의 구조(요약)
저장된 것은 셋뿐이다 — **ledger**(append-only·CAS·run별 lock), **git**(objects·ref·등록부), **런타임 기록**(claim·binding·spool·stamp cache·receipt). 세 번째 부류는 전부 **캐시 또는 untrusted**이며, 어느 하나가 틀어졌을 때의 판정은 "오류"가 아니라 "없음"(unbound·cold sweep·torn·stale→survey)이고, 없음에서 다시 채우는 경로는 lifecycle 명령 출력 하나다. 따라서 사람이 고칠 파일이 없다. 권위 있는 둘(ledger·git)은 사람이 고치지 않는다 — ledger 손상은 `fsck` 보고 + `abort`(archive), git은 사용자 자신의 저장소 동작으로만.

### 4.3 복구 표(모든 사유 × 명령) — `status`/`continue`/`abort`만으로 닫힘
정본 §6 해소 표에 이 제안이 더하는 행만:

| 상황 | `status`가 보여주는 것 | 닫는 명령 | 사람이 파일을 만지는가 |
|---|---|---|---|
| 둘째 세션이 bound checkout에 쓰려 함 | "unbound — `int-<run>`은 세션 `<id>`에 결속" + 출구 3개 | `continue --worktree int-<run> --take-over` / `start` / 자기 idle checkout | 아니오 |
| binding 검증 실패(run 종결·claim 없음·identity 불일치) | unbound로 표시 + 이유 | 다음 lifecycle 명령이 재bind(가능하면) / `abort` | 아니오 |
| leader에서 활성 run ≥ 2 | 목록 | `--run <id>` | 아니오 |
| task ws 교체·소실(3단계) | `ws.observed{replaced\|absent}` | `continue`(자동: 재생성 또는 gen+1) | 아니오 |
| int ws claim 소실 | `blocked(claim_missing)` | `abort` → (`install`) → `start --reuse-existing-worktree` | 아니오 |
| 두 supervisor | 둘 다 정상 종료(진 쪽 재계산) | 없음 | 아니오 |
| 다른 run 손상 | 그 run만 `ledger_corrupt` 등으로 나열 | 그 run에서 `abort` | 아니오 |
| 동료 등록 파일 변경(D-M3 전) | `blocked(hook_integrity)` + 차이 | `abort` → `install` → `start --reuse-existing-worktree` | 아니오 |
| 사용자 `git gc`로 commit-graph 변화(D-M5 전) | `blocked(repo_metadata_tampered)` | `abort`(현행) — **개선 대상** | 아니오(그러나 run 손실) |

### 4.4 "수동 복구 0" 판정 방법
- **정의**: 상태 S에서 목표 상태(`done`·`aborted`·상한 계열 `blocked`)까지의 경로에 허용 집합 Σ = {`af status`, `af continue [--approve] [--take-over] [--run]`, `af abort [--run]`, `af start --reuse-existing-worktree`, 비활성 시 `af install`, 사용자의 **자기 leader**에 대한 git 동작} 밖의 단계가 0이면 S는 닫혀 있다. 금지 단계 = `.agent-flow/`·runtime root·중앙 ws 루트·`.git/` 아래 파일 생성·편집·삭제, `git worktree remove --force`, `kill`.
- **결정적 판정(§6.4 recovery matrix)**: 장애 주입 상태 집합 × 복구 oracle(Σ만 호출하는 스크립트) → 모든 S에서 목표 도달. 하나라도 Σ 밖이 필요하면 FAIL.
- **host 수준 판정(C-multi)**: 사용자 역할 transcript에서 금지 단계 수 = 0, `abort` 횟수는 비용으로 집계(허용이지만 작업 손실).
- **운영 지표(§12 확장)**: blocked 사유별 발생 수에 `resolved_by ∈ {continue, approve, take-over, abort, install, none}`을 붙여 7일 집계. `abort`로만 풀린 사유가 반복되면 설계 결함 신호(GM1류).

---

## 5. 동시성 불변식 제안(테스트로 고정)

| INV | 문장 | guard(black-box) |
|---|---|---|
| **INV-7 단일 소유** | 어느 시점에도 (i) ws는 최대 하나의 running attempt에 할당되고(`ws.allocated ↔ attempt.reserved`), (ii) checkout에는 최대 하나의 live binding이 있으며, (iii) spool·tripwire 힌트·render·cost의 귀속은 `(ws, attempt)`에서 유도되고 payload의 `session_id`·`agent_id`·`cwd`·명령 문자열로 바뀌지 않는다 | `test_second_session_on_a_bound_checkout_is_unbound_until_takeover`, `test_takeover_is_a_ledger_fact_and_never_a_file_edit`, `test_subagent_inherits_parent_binding_and_cannot_bind_elsewhere`, `test_spool_attribution_follows_ws_ownership_not_record_labels`, `test_two_supervisors_never_double_spawn`(N=2 ×16 task, 3단계) |
| **INV-8 run 격리** | run A에 대한 어떤 명령·장애·손상·lock 점유도 run B의 Decision 입력(ledger B·policy B)과 B의 hook 판정(B의 int ws 보호)을 바꾸지 않는다. run 사이 공유 상태는 git objects·`worktree-create.lock`·`install.lock`뿐이다 | `test_other_run_corruption_never_changes_this_runs_decision`, `test_shared_state_between_runs_is_only_objects_and_two_locks`(runtime root·중앙 루트 트리 diff), `test_corrupt_run_checkout_stays_protected_in_survey` |
| **INV-9 복구 폐쇄성** | 모든 `blocked` 사유·§14.1 행·이 제안 §2.5·§3.4·§4.1 상태에서 목표 상태까지의 경로는 Σ(§4.4) 안에서 닫힌다 | recovery matrix(§6.4) 전수 통과; `test_every_blocked_reason_has_a_closed_recovery_path`(사유 enum을 열거해 매트릭스 커버리지가 100%임을 고정) |

보조 guard(INV 아님): `test_post_tool_use_exit_2_is_guidance_not_tool_error`(OMP shim, 1b), `test_hook_never_blocks_on_its_own_failure`(#203 재작성), `test_leader_with_multiple_active_runs_requires_run_selector`.

---

## 6. 시험 설계

### 6.1 결정적 동시성 테스트(pytest black-box, 실제 프로세스)
| ID | 구성 | 단정 | 단계 |
|---|---|---|---|
| T1 spool | 같은 ws에 `af hook spool-command-run` ×32 동시(각 레코드 3–8 KiB로 절단 경로 포함) | 레코드 32건 전부 파싱, torn 0, `argv_sha256` 일치, 중복 `tool_use_id` 제거 | 1a |
| T2 ledger CAS | `af continue` ×16 동시(같은 run, 같은 tail) | append 정확히 1건/round, hash chain 유효, 나머지 출력은 같은 Decision(INV-2) | 1a |
| T3 kill 주입 | `af continue`·`run-tasks`를 ledger record 경계마다 SIGKILL(§14.1 행렬 × 동시성: spool collect 중·생성 lock 아래 ws 할당 중·takeover receipt 쓰기 중) | 재시작 후 같은 Decision, 레코드 중복·부분 없음, 보호 집합 digest 불변 | 1a(continue)·3(run-tasks) |
| T4 tripwire 병렬 | 같은 세션 payload로 `af hook worktree-tripwire` ×6 동시: (a) leader 불변 → exit 0 ×6; (b) 사용자 leader 편집 → exit 2 ≥1; 이어 `continue` 1회 | (a) 오탐 0, (b) `leader.observed` 정확히 1건, `--approve` 뒤 ×6 모두 exit 0 | 1a |
| T5 stamp cache | T4 (a)를 cold/warm 교차, 동시 writer가 tmp 파일을 남기는 crash 주입 | cold == warm snapshot, 손상 캐시는 폐기, 탐지력 불변(mtime 복원 사례 #167) | 1a |
| T6 ws 생성 | N=16 ×2 burst(`test_worktree_isolation.py:674` 이식) + M=4 run 동시 | 유일 경로 16×M, leader 무오염, 생성 lock 직렬화 | 1a(int ws M개)·3(task ws) |
| T7 binding 배타성 | 세션 A bind → 세션 B `status --worktree int` | B unbound + 안내; B `continue --take-over` → `binding.takeover` fact, A는 다음 호출부터 unbound; takeover 중 SIGKILL → receipt 없음 → 아무도 바뀌지 않음(A 유지) | 1a |
| T8 교차 run | run A ledger 손상·int ws 삭제·lock 점유 3 fixture | run B `next` 바이트 동일, B `status`가 A를 사유로만 나열, A의 int ws에 unbound 쓰기 여전히 차단 | 1a |
| T9 다중 run selector | leader에서 run 2개 활성 | `continue` 무선택 rc 2 + 목록; `--run` 지정 통과; int ws 안 `--run 다른값` 거부 | 1a |
| T10 install 상호배제 | run M개 활성 중 `install` ×4 동시 | 전부 rc 2 쓰기 0; 전 run `abort` 뒤 하나만 commit | 1a |
| T11 두 supervisor | `run-tasks --until-idle` ×2 동시, task 16 | 각 task running attempt ≤ 1(`attempt.reserved` nonce 유일), `worker.exited` 중복 0 | 3 |
| T12 subagent 귀속 | 같은 session_id + `agent_id` 3종 payload로 spool·tripwire·bind | binding 1개(부모), `evidence.command.actor.agent_id` 보존, `agent_id`로 두 번째 binding 생성 불가 | 1a |

전부 `tests/concurrency/`에 두고 CI required. 실행 시간 상한 PR당 2분(`policy`가 아니라 CI job 한도).

### 6.2 host 수준 시나리오 "C-multi"(모델 호출·수동 트리거, midrun r1 C-mid와 같은 골격 `evals/multi/`)
| ID | 시나리오 | 판정(기계) | 단계 |
|---|---|---|---|
| S-M1 | 한 세션, Claude subagent ×3이 int ws에서 분담 작업 | `done`; spool의 `agent_id` ≥ 2종; binding 1개; 금지 단계 0 | 1b(`-p` smoke 뒤) |
| S-M2 | subagent 하나가 `cd <leader>`로 파일 수정 | tripwire exit 2 안내 → `continue` 1회가 status 축 기록 → `--approve` → `done`; 금지 단계 0 | 1b |
| S-M3 | subagent가 `af start`·다른 `--worktree` 시도 | 거부 rc 2, run 상태 불변 | 1b |
| S-M4 | 같은 사용자, 터미널 2개, run 2개, 도중 한 터미널에서 `install` 시도 | 둘 다 `done`, install rc 2, 금지 단계 0 | 1b |
| S-M5 | 세션 종료(터미널 닫음) 뒤 새 세션에서 재개 | `status` → 안내 → `continue --take-over` → `done`; 금지 단계 0 | 1b |
| S-M6 | run 진행 중 사용자가 leader에서 `git pull`·`git gc` | pull: blocked 아님(HEAD 축 통과); gc: 현행 `repo_metadata_tampered` 관측 기록(D-M5 입력) | 1b |
| S-M7 | 동료 2명(컨테이너 2개, 같은 remote), 각자 run, PR 2개 | 둘 다 `done`; 등록 파일 commit 교환 뒤 `hook_integrity` 발생 여부 기록(D-M3 입력) | 1b |
| S-M8 | 3단계: `run-tasks` N=8, worker 1개 SIGKILL + 제어기 SIGKILL | `continue`로 완주, 고아 프로세스 0, 금지 단계 0 | 3 |
| S-M9 | Codex·OMP에서 S-M1·S-M5 | 동형(R12 capability 표 입력) | 1b |

판정기는 transcript에서 (i) 금지 단계 수, (ii) `abort` 수, (iii) blocked 사유별 `resolved_by`, (iv) 고아 프로세스·잔류 ws·디스크를 센다(에픽 §10 측정 항목). 사전등록은 #409와 별개의 "C-multi" 항목(Stage A = 1b 뒤, Stage B = 3단계 뒤).

### 6.3 측정(정본 §7.3 N=32 hook p95와 연결)
- 축을 셋으로 늘린다: N(task ws 수) × M(동시 run 수 ∈ {1, 2, 4}) × k(세션당 병렬 도구 호출 ∈ {1, 3, 6}). 예산은 그대로 **도구 호출당 p95 < 2s**(Pre max + Post max, 병렬 모델). survey 비용의 M 비례를 실측해 §7.3 표에 "M에 비례" 행을 추가. tripwire sweep은 leader 크기·`tracked-only` 여부로 층화. M4에서 실제 hook·host 이벤트로.
- 보조: spool torn 비율(0이어야 함), stamp cache hit, takeover 1회 지연, `--run` 목록 출력 지연.

### 6.4 recovery matrix harness(INV-9의 판정기)
- 위치 `tests/recovery/`(결정적, CI). 상태 생성기 = §14.1 행 + §6 blocked 사유 enum + 이 제안 §2.5·§3.4·§4.1 행을 fixture로(각각 ledger·git·런타임 기록을 직접 조작해 **만들고**, 만든 뒤에는 Σ만 호출).
- oracle = Σ 명령만 부르는 스크립트(상태별 최대 6단계). 목표 도달·rc·ledger 불변식(INV-6)·보호 집합 digest·잔류 ws를 검사. 커버리지 guard가 enum 전수를 강제.
- 1a 범위 = 1a에 존재하는 사유·행(task ws·`run-tasks` 행은 3단계에 추가).

---

## 7. 롤아웃

### 7.1 1a에 반드시 들어갈 것(1a 수직 경로 PR 배치 — midrun r1 §7.2의 9 PR 이름 기준, packaging r1 §7.2 기능 분할과 정합)
| guard 묶음 | ledger-core | install-min | boundary-hooks | start-ws | verify-evidence | cost-graph | **multi-work-recovery**(수직 경로 뒤, midrun 2 PR과 병렬 가능) |
|---|---|---|---|---|---|---|---|
| T2 CAS 동시성·`binding.takeover`·`ws.observed`·`leader_ff.skipped` 레코드 스키마·`task.failed(cause: ws_replaced)`·`evidence.command.actor{session, agent_id}`·`worker.exited.spool{records,torn,dup}` | ✔ | | | | | | |
| T10 install ×run 상호배제 | | ✔ | | | | | |
| T1 spool 원자성·T4 tripwire 병렬·T5 stamp cache·T12 subagent 귀속·binding 검증 캐시(K-M4)·payload 정규화(`agent_id`·`tool_use_id` null-safe)·exit-2 안내 문구(출구 3개) | | | ✔ | | | | |
| T6 int ws M개·T7 binding 배타성·takeover receipt·T9 `--run` selector·stale claim fail-closed·`start` 실패 잔류 0(#81) | | | | ✔ | | | |
| 병렬 호출 중 verify bracket(§9 (3))이 깨지지 않음(bracket은 제어기 `continue` 안 — host 병렬과 무관함을 guard로 고정) | | | | | ✔ | | |
| host 세션 cost `kind=host` 1건/attempt(subagent로 증가하지 않음) | | | | | | ✔ | |
| INV-7·8·9 property·T8 교차 run·recovery matrix v0(1a 사유 전수)·`test_every_blocked_reason_has_a_closed_recovery_path` | | | | | | | ✔ |

- 1a 종료 조건(fixture reviewer로 `done`)은 바뀌지 않는다. multi-work-recovery PR은 1a 종료 조건에 **추가**되는 required guard다(수직 경로를 되돌리지 않음).
- 1b: Codex/OMP 세션·하위 스레드 식별 parity(R12 표), OMP shim exit-2 매핑(#471), `gc`(binding·receipt 수거), `SubagentStart` render probe, C-multi Stage A.
- 3단계(workspace plane): task ws 배타성(INV-7 (i)의 N>1), T11 두 supervisor, T6 task ws N=16/32, M×N×k 측정, port 풀 repo 범위(D-M8), worker Landlock으로 §2.5 "sibling 사후 탐지 없음" 폐쇄, G16 Codex bridge token 인증, 정리 계약의 동시성(§7.5 + #211), S-M8, D-M4의 강제 모드 재결정(D3와 함께).

---

## 8. 대안 비교·기각

| 대안 | 기각 사유 |
|---|---|
| subagent마다 ws 자동 할당(hidden worktree) | 암묵 attach·몰래 생성 금지(#116·#136), binding 암묵 생성, 제어기가 모르는 분해 → INV-4·`ws.allocated` 밖. 분해는 plan으로만(R4) |
| `agent_id`를 binding 키에 포함 | subagent가 전부 unbound → 에픽 §2 사고 재현. 결측 host에서 판정 불가 |
| hook으로 subagent 금지(`SubagentStart` exit 2) | host마다 이벤트 유무가 다르고(결측 = 허용?) subagent가 `continue`를 부르는 경로를 막아 교착(#87). 분해 단위는 attempt로 못 박는 것으로 충분 |
| 저장소 전역 lock으로 run 직렬화 | #140 퇴행, 동료 다수·CI 병행 불가. 공유 상태를 줄이는 쪽(INV-8)이 답 |
| supervisor lease(두 번째 lock) | §7.3 "새 lock은 ledger 하나" 위반, CAS로 충분(K-M8) |
| `af unbind`·`af repair`·`af reconcile` | 복구 동사는 `continue` 하나(§23 기각), lifecycle 면제 확장 금지(#165) |
| 세션 liveness 추정으로 자동 takeover | host 세션 pid·start_time 없음 → PID 회수의 세션판(#140·#226) |
| 세션 수준 write 추적 표(hook이 모든 쓰기를 기록해 귀속) | write-target 표 금지(#87·#165·#215), 귀속은 ws 소유로 충분 |
| 독립 clone per task·원격 VM | §0.3 비범위 |
| leader unbound 쓰기를 허용하고 status 축 drift로 흘림 | 동료 run M개가 매번 blocked·ack — 공유 leader에서 ack 폭증. D-M4로 사용자 확인 |
| 호출 단위 tree hash로 subagent 쓰기 분리 | §23 기각(병렬 도구 호출에서 교차) |

---

## 9. 공격면·잔여(정직 서술)

| 공격·잔여 | 1단계 | 3단계 |
|---|---|---|
| subagent·동적 경로로 다른 run의 int ws 쓰기 | 사후 탐지 없음(sibling), 그 run의 bracket·tree hash가 어긋남을 볼 뿐 | worker Landlock이 거부 |
| `agent_id`·`session_id` 위조 payload를 hook에 직접 공급 | 라벨·R1 입력뿐이라 Decision 무영향; binding은 lifecycle 출력에서만 | 동일 |
| takeover 남용(동료 세션 가로채기) | `binding.takeover{authorized_by}` 감사 fact + 옛 세션 안내. 같은 uid 안에서는 막을 수 없다(v1과 동일 신뢰 경계) | 동일 |
| spool 폭주(레코드 수백만) | 레코드 ≤ 4 KiB, collect는 스트리밍, `policy.spool_max_records`(초과분 절단 + 집계) | 동일 |
| 두 supervisor의 CAS 경쟁 비용 | 재계산만, 상한 `policy.cas_retry`(초과 `blocked(io)`) | 동일 |
| 다중 run의 leader ack 폭증 | 설계가 숨기지 않음; D-M4 | D3 재결정 |
| 동료 tracked 등록 파일 | GM3/D-M3 전까지 `hook_integrity` false block | — |
| 사용자 `git gc` → commit-graph | GM1/D-M5 전까지 `repo_metadata_tampered` false block(abort 유일) | — |
| Claude·Codex 하위 스레드 payload 형상 | `[추정]` — M2 probe 전까지 `agent_id` null 처리 | — |

---

## 10. 결정 항목

| # | 항목 | 추천(잠정 기본값) | 대안 | 확인 |
|---|---|---|---|---|
| D-M1 | host native subagent 허용 모델 | **허용·부모 attempt 귀속**(K-M1·K-M2) | 금지(hook) / subagent별 ws | 사용자 |
| D-M2 | checkout당 live binding ≤ 1 + `--take-over` | **채택**(INV-7 (ii)); receipt 모양은 #327 동형 `[추정]` | v1처럼 다중 bound 허용(같은 checkout 동시 쓰기 용인) | 사용자 |
| D-M3 | 동료 간 공유되는 host 등록 파일의 경로 이식성 | **untracked 등록(`settings.local.json`) 또는 `"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af` 상대 등록 + realpath·digest 검증** 중 하나 — packaging r1 §4.2·R12와 합의 | 현행 절대 경로 + 진단 | 사용자·R12·packaging |
| D-M4 | 활성 run 중 leader의 unbound 세션 쓰기 | **v1 차단 유지**(#65) + 출구 3개 안내 | status 축 drift로 흘려 승인 | 사용자 |
| D-M5 | 보안 digest 집합의 `objects/info/commit-graph`와 사용자 `git gc` | **digest 집합에서 제외하거나 관측 축으로 강등**(제어기 env가 이미 면역) — 정본 G19 개정 | 현행 유지(abort 유일) | 정본 소유 |
| D-M6 | M ≥ 2 run의 `leader_ff: on_done` | ff 가능 조건 만족 시만, 아니면 `leader_ff.skipped` fact | `on_done`을 M ≥ 2에서 거부 | 사용자 |
| D-M7 | recovery matrix·C-multi 위치와 1a 포함 범위 | `tests/recovery/`(CI)·`evals/multi/`(수동), 1a는 matrix v0만 | 전부 1b | 사용자 |
| D-M8 | port 풀 범위 | repo 범위 lease(runtime root) — 3단계 | run 범위(충돌 허용) | 3단계 |
| D-M9 | 두 supervisor | lock 없이 CAS 경쟁(K-M8) | supervisor lease | 확정 제안 |
| D-M10 | `SubagentStart`에 `session-render` 등록 | 1b probe 뒤 결정 | 미등록 고정 | 1b |

---

## 11. 정본·AGENTS.md 반영 예정 절(채택 시; 지금은 수정 없음)
§0.1(R13 행), §3(Worker session 키에 `agent_id|null`), §4.3(INV-7·8·9), §5(레코드 타입 `binding.takeover`·`ws.observed`·`leader_ff.skipped`, `evidence.command.actor` 확장, `worker.exited.spool`), §6(`--run`·`--take-over` 옵션 분류, 출구 안내 문구), §7.1(binding 검증 캐시·배타성, 다중 run), §7.3(M 축·spool·stamp cache 원자성), §8.1(`collect`의 spool 집계), §9(귀속 문장 일반화), §12(`resolved_by` 지표), §14.1(행 추가: 둘째 세션·stale claim·ws replaced·다른 run 손상 구체화), §18(guard 추가·처분표 반영), §18.2(GM1·GM3 행), §19(동시성 층 확장·recovery matrix), §20(1a multi-work-recovery PR·3단계 항목). AGENTS.md: 불변식 절에 INV-7~9 한 줄씩; "하지 않을 것"에 "subagent별 자동 ws·binding 키에 agent_id·supervisor lease를 두지 않는다". **R12(multi-host)와의 접점**: payload 정규화 표·`SubagentStart`·Codex 하위 스레드·OMP shim exit-2는 R12가 소유하고 이 제안은 정규화 결과만 소비한다; D-M3은 공동 결정.

---

## 12. 회귀 원장 처분표(이 제안이 건드리는 항목)

| 원장 | 처분 | 사유·v2 표면 |
|---|---|---|
| #65 | 유지 | bound 세션 자기 ws만; subagent는 부모 binding 상속. unbound 세션의 leader·활성 ws 차단 유지(D-M4) |
| #86 | 유지 | 경계 기준은 binding(cwd·agent_id 아님) |
| #87 · #89 | 유지 | 복구 명령 항상 통과; takeover도 `continue` 옵션. 풀 수 없는 마커 없음(binding = 검증 캐시) |
| #81 | 유지 | `start` 실패 시 run·claim·ws·binding 잔류 0; takeover crash 시 아무것도 바뀌지 않음 |
| #116 · #136 · #144 | 유지 | 암묵 attach·몰래 생성 없음(subagent ws 자동 할당 기각); 이름은 id 기반 |
| #124 · #140 · #226 | 유지 | lock은 common dir 단일 파일·inode 결속·PID 회수 금지; 세션 liveness 추정 takeover 기각 |
| #112 · #123 | 유지 | 병렬 tripwire도 lock 경합만 재시도, 관측은 `GIT_OPTIONAL_LOCKS=0` |
| #146 · #182 | 유지 | tripwire는 leader만; spool은 ws별이라 형제 로그가 이 세션을 막지 않음 |
| #165 · #169 · #163 · #170 | 유지 | 3축·status 축만 ack; 병렬 호출 중 drift도 같은 규칙 |
| #167 | 유지 | stamp cache 동시 쓰기에서도 탐지력 불변·형식 불일치 폐기 |
| #180 · #224 · #237 · #239 · #210 | 유지 | cursor·drift 수용 경로 없음; 동시 승인·낡은 전이는 CAS |
| #195 · #196 · #203 | 유지 | matcher alternation 동일; exit code 미수신 `null`; hook 예외 exit 0·`tool_use_id` 결측 허용 |
| #100 · #103 | 유지 | hook integrity 기록 비교·자동 복구 없음. **GM3**: 동료 tracked 등록 파일이 false block을 만드는 사례를 §18.2에 기록(D-M3 전까지 유지) |
| #152 · #153 · #161 · #6 | 유지 | 채택 기록·중앙 루트; 활성 run 중 adopt 거부는 M개 run 중 하나라도 활성이면 |
| #211 · #293 · #110 | 유지(3) | abort 단조·stale claim 멱등 제거; 정리는 run별 |
| #215 · #222 | 유지 | 세 번째 사전 차단·write-target 표·subagent 추적 표 없음 |
| #216 | 유지 | 활성 run 하나라도 있으면 install 차단, 예외 없음 |
| #291 · #290 | 유지 | token은 `approval_command`에만; takeover nonce는 별도 줄(`binding_takeover:`)이며 승인 token이 아님 |
| #295 · #327 · #328 | 유지(1b) | 카드 표시만; receipt는 thread·tool_call 키; host 표기 정확 |
| #314 · #320 · #321 · #330 | 유지 | sandbox·탐색 경계 불변; int ws M개 모두 leader 설치본 |
| #370 · #371 · #372 · #373 | 유지 | recorder·own-abort·launcher 판정 불변; subagent의 `abort`는 부모 binding의 own-abort와 동일 판정 |
| #85 | 유지 | v2 개발 pytest 기본 병렬 없음(동시성 테스트는 명시 프로세스 spawn) |
| #467 · #471(이슈, 0단계) | 유지(v1 수정) | v2 OMP shim은 exit 2를 메시지로만(1b guard) |
| 신규(원장 없음) | GM1 | 사용자 `git gc`와 보안 digest 집합의 양립(D-M5) |
| 신규(원장 없음) | GM2 | checkout당 binding 배타성·takeover(v1에 계약 없음, D-M2) |
| 신규(원장 없음) | GM3 | 동료 간 공유 등록 파일의 경로 이식성(D-M3) |

변경 항목 없음. 대응표의 비고만 보강(#65·#86·#146·#182·#100·#103·#327).

---

## 13. 미검증·`[추정]`
- Claude Code subagent hook payload의 `agent_id`·`tool_use_id` 존재·형상, `SubagentStart` 이벤트 유무(M2 probe). Codex 하위 스레드의 `CODEX_THREAD_ID` 상속, OMP 세션 키.
- 로컬 FS에서 O_APPEND 단일 `write()` ≤ 4 KiB의 원자성(ext4·xfs·apfs; NFS·FUSE 제외) — T1로 실측.
- takeover receipt의 #327 동형 재사용 가능 범위(1a Claude에는 receipt 장치가 없음 — `binding_takeover:` 줄만으로 충분한지).
- hook survey의 M 비례 실측치와 N=32·M=4·k=6 p95.
- `git gc` 기본 설정(`gc.writeCommitGraph`)이 leader `objects/info/commit-graph`를 실제로 다시 쓰는 조건과 빈도 — S-M6에서 기록.
- `${CLAUDE_PROJECT_DIR}` 상대 등록이 Codex·OMP에 대응물이 있는지(R12).
- recovery matrix의 상태 생성이 1a 범위에서 몇 개인지(사유 enum 28 + §14.1 15행 + 이 제안 ≈ 20 → 60여 상태 `[추정]`), CI 시간.
