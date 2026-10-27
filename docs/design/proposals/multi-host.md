# R12 제안 — 다중 host(Claude Code · Codex CLI · OMP · Pi · generic) 안정 동작: host 중립 코어 · adapter 계약 · conformance suite · 팀 사용 (§0.1·§0.2·§1·§2·§3·§5·§6·§8·§8.2·§8.3·§9·§12·§13·§15·§16·§16.1·§16.2·§17·§18·§18.2·§19·§20·§21 보강)

상태: **r1 (r0 + 리뷰 반영, 채택).** 사용자 승인("추천대로 진행")에 따라 정본(`agent-flow-v2-design.md`)을 **v2.7**로 개정하고(§10), 대응표(`docs/regression-ledger/v2-mapping.*`)의 비고(`multi r1`)를 맞췄다. 리뷰 원문: **A** = `docs/reviews/multi-host-r0-gpt6-astra.md`(GPT-6-astra, 18건 + D-H 판정표), **B** = `docs/reviews/multi-host-r0-fable51.md`(Fable 5.1, 1-1~1-22 + 외부 사실표 + D-H 판정표). 처분표는 §13. R13(`multi-work.md` r1)과 겹치는 결정은 **통합 결정 U1–U4**(§0.0)로 하나만 두고 양쪽 문서가 같은 번호·문구로 참조한다. 사용자 정정(r1 반영): 팀 공유 등록 파일 결정은 Claude 전용이 아니라 **host 중립 원칙**(U2)으로 세운다 — Claude 위치는 1a 구현 예시일 뿐이다; 팀 스킬 추가·제거 UX는 별도 제안 **R14**에서 다루며 이 문서는 skill 배포 위치를 adapter 책임으로만 남긴다.
입력: r0, 리뷰 A·B, 정본 v2.6(§0·§1·§2·§4.3·§5·§6·§7.2·§8·§8.2·§8.3·§9·§12·§13·§15·§16·§16.2·§17·§18·§20·§21), 제안 `packaging-install.md` r1(K4·K7·K9·K12, §4.1·§4.2·§4.5·§4.8·§5.1·§5.7·§7, P6·P17)·`composition-graph.md` r1·`stage1-gaps-recommendation.md` r2(G6·G16·G19·G24·D15)·`midrun-conversation.md` r1(K8·K13, D-R5·D-R15·D-R19·D-R21, §7.2)·`multi-work.md` r1, `AGENTS.md`, 대응표(hooks-host 28행·installer-host 3행), 원장·guard·hook 원문 `references/v1@b421c977/`(읽기 전용: `ledger.md` #4·#17·#19·#29·#39·#42·#44·#50·#52·#54·#62·#64·#65·#81·#86·#87·#88·#100·#103·#146·#151·#160·#162·#164·#181·#195·#196·#197·#203·#209·#228·#232·#260·#270·#295·#318·#319·#326·#327·#328·#344·#354·#371·#372; `hooks/guard-host-worktree.sh:54-57`·`record-command-run.py`·`bind-host-worktree.py:35-73`·`show-phase-status.sh`; `tests/test_host_protection_matrix.py`·`test_host_connection_status.py`·`test_host_continue_receipt.py:444-470`·`test_record_command_run_hook.py:100-112`·`test_installer_single_source.py:1045`·`test_reviewer_launch_policy.py`·`test_hook_integrity.py:40-50`), 외부 문서·소스(§0.1 표 — 이 라운드에 다시 읽은 것은 `[문서]`, 못 읽은 것은 `[추정]`).

**사용자 요구(원문 취지)**: "Claude 혹은 Codex, OMP, Pi 등 기타 여러 에이전트에서도 안정적으로 동작될 수 있게끔 설계. 프로덕트 레벨로, 나중에 회사 동료들과 같이 쓴다." 판단 기준 1순위(사용자): **동료 여럿이 정상적으로 협업할 때 false block·수동 복구·작업 깨짐이 없을 것.**

---

## 0.0 통합 결정 U1–U4 (R12 = R13 공통; 양쪽 문서에 같은 번호·문구)

| # | 통합 결정 | 소유 | 근거 리뷰 |
|---|---|---|---|
| **U1 take-over 프로토콜** | 사용자 동작은 `af continue --worktree int-<run> [--run <id>] --take-over` 1회(옵션, 새 동사·새 면제 아님). **CLI는 호출 세션을 모른다**(정본 D-R5)이므로 CLI 층의 take-over는 **attempt 회전**이다: 관측 → `attempt.reserved{task, attempt+1, nonce′, cause: takeover, supersedes_attempt, principal, recorded_by}` CAS append(**이것이 유일한 commit 지점**) → 이전 token 폐기(INV-4 host attempt 회전 = token 폐기만) → `cost.call(kind=host, incomplete)` 선기록 → stdout에 v1 호환 `status_json:`·`next_command:` 줄 + **`binding_takeover: <attempt>:<nonce_digest>` 줄** 출력. **전진 0**(take-over 호출은 관측·회전·출력까지; 다음 `continue`가 전진). hook 층(있을 때)은 PostToolUse bind가 그 줄을 읽어 새 binding `(session, checkout, run, attempt)`을 `O_EXCL` tmp + rename으로 쓰고 옛 binding을 `.superseded{by_attempt, at}`로 바꾼다. **binding은 저장된 권위가 아니라 ledger의 투영**: 유효 조건 = claim 존재 ∧ checkout 등록 identity 일치 ∧ `binding.attempt == 그 run의 최신 attempt` ∧ 이 checkout의 최신 binding이 이 세션(INV-7(ii)). crash 의미: ledger append **전** 사망 = 아무것도 안 바뀜; append **후** 사망 = 새 attempt가 소유(옛 세션은 attempt 불일치로 다음 호출부터 unbound, 새 세션은 다음 lifecycle 출력에서 bind) — ledger와 파일이 갈라지는 상태가 없다. 별도 티켓 파일·receipt 장치 없음(1a Claude에 receipt가 없다는 R13 §13 지적 해소). 반복 take-over는 attempt+1 멱등 회전, 다른 run에 bound된 세션·bound 세션 자신의 take-over는 hook이 거부(INV-7(ii)·#65·#86; 단일 세션 이동은 1단계 **미지원** — R13 D-M15), generic/degraded(hook 0)에서는 binding 개념이 없어 take-over = attempt 회전뿐이고 **둘째 세션 배타성은 보장되지 않는다**(`degraded_delta` 행). `blocked(attempt_held)`는 두지 않는다(INV-1로 계산 불가 — CLI가 세션을 모름). **1단계 한계(정직 서술)**: 옛 세션이 이미 실행 중인 도구 호출의 쓰기는 막지 못한다(host 세션 pid 없음) — 다음 호출부터 R1 차단, 섞인 상태는 `evidence.tree`·verify bracket이 잡는다; 3단계 spawned worker는 pgid 종료. take-over는 승인이 아니라 회전이므로 `authorized_by`를 쓰지 않고 `principal`(CLI principal 유도 D-R15)만 기록한다 | R13 D-M2·D-M14 ↔ R12 D-H7 | A#10 · B 1-3 · R13 A#2·#3·#12 · R13 B A2·A5·A22 |
| **U2 팀 공유 등록 — host 중립 원칙** | (1) **hook·skill 등록은 기계 로컬·untracked가 원칙**이고, 저장소에 tracked로 공유하는 것은 **host 무관 팀 pin 파일 하나**(`.agent-flow/team.yaml`, D-H5)뿐이다. (2) 각 host의 로컬 등록 위치·형태는 **adapter의 `register` 동사**가 정한다(§3.2 표; Claude `.claude/settings.local.json`은 1a 구현 예시이지 팀 기제가 아니다). (3) 로컬 전용 파일이 없는 host는 install이 그 등록 파일을 `info/exclude`로 untracked 보장하고, 보장 불가(이미 tracked·`.claude`류 디렉터리 symlink·host discovery가 gitignore를 적용 `[추정]`)면 **그 host를 degraded(등록 0) + 안내**로 둔다 — 절대 경로를 tracked 파일에 merge하지 않는다. (4) int ws carry 규칙도 host 중립: adapter가 등록의 `scope ∈ {repo_root, cwd}`를 선언하고, `repo_root`(host가 저장소 루트/main checkout의 파일을 worktree 세션에서도 읽음)면 carry 없음, `cwd`면 `ws.allocated`가 int ws에 같은 managed 항목을 쓰고(`info/exclude`는 common dir라 int ws에도 적용) digest를 `ws.allocated.host_registrations{host→{file, digest, carry: none\|copied}}`로 기록(P17). (5) hook integrity(#100·#103)는 **managed 항목의 정규화 형태**(인용 정규화·realpath)만 비교하고 동료가 바꾼 비관리 키는 진단으로 분리한다 → 동료의 commit이 내 기록과 달라도 위반이 아니다(guard `test_registration_file_committed_by_another_machine_is_not_an_integrity_violation`). (6) tracked 공유 파일(`.claude/settings.json` 등)에 **이식형**(`"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af …` + realpath·digest 검증) 등록을 쓰는 것은 adapter optional capability `portable_registration`을 가진 host의 **opt-in**(`install --registration shared`, 1b)이지 기본이 아니다. (7) skill 배포 위치(entry 링크 `.claude/skills/agent-flow`·`.agents/skills`·`.omp/skills`…)는 adapter `register`의 책임이며 같은 untracked 원칙을 따른다 — 팀 스킬 추가·제거 UX는 **R14**(별도 제안)에서 | R12 D-H4·D-H5 ↔ R13 D-M3 | A#8·#9 · B 1-4·1-21(g) · R13 A#11 · R13 B A8 · 사용자 정정 |
| **U3 불변식 번호** | R13의 INV-7(단일 소유)·INV-8(run 소유 가변 상태 분리)·INV-9(복구 폐쇄성, **resume-closed / abort-only 2층**)을 정본 §4.3 INV 체계에 확정한다(문장은 R13 r1 §5 = 정본 §4.3). R12는 새 INV를 만들지 않고 **INV-2 부기**("Decision은 host 종류·hook 유무·host 보고값과 무관 — `actor.host`·`host_compat`·`worker.started.host*`·`evidence.command(source=hook)`를 전부 치환해도 같은 Decision")로 고정한다(guard `test_decision_is_independent_of_host_adapter`) | R13 §5 | B 1-1 · R13 B A1·A6 · R13 A#5·#7 |
| **U4 보안 digest 집합 개정(정본 G19)** | `objects/info/commit-graph`·`info/grafts`를 보안 digest 집합에서 **제외하고 관측 축(기록만)으로 강등**한다 — 제어기 env(`core.commitGraph=false`·`GIT_GRAFT_FILE=/dev/null`)가 이미 면역이고, 1단계 worker는 host 세션이라 그 세션의 `git commit`·`fetch`가 git 기본값(`gc.auto`·`gc.writeCommitGraph`)으로 commit-graph를 다시 써 run이 **자기 유발 abort 전용 차단**에 빠진다. `shallow`는 **유지**(제어기 env로 면역이 안 되는 `--is-ancestor` 증명 입력; `start` 거부 + run 중 변화는 `repo_metadata_tampered`). 남는 집합: `refs/replace/`·`objects/info/alternates`·`shallow`·repo `config`(+include)·`hooks/`·`info/attributes` | R13 D-M5 | R13 B A7 · R13 A D-M5 |

---

## 0. 핵심 결정 (요약; r0 대비 바뀐 것은 **r1**)

| # | 결정 | 근거 § |
|---|---|---|
| K1 | **r1** 보장을 셋으로 분리한다(A#2·B 1-1): (a) **판정 동등성** — `next(ledger, policy)`·`done` 전제·`evidence.verify/test_first/spec/review/tree/integrity`·3축 leader drift·보호 집합·INV-1~6은 host hook의 유무·종류·버전을 입력으로 갖지 않는다(**같은 ledger면 같은 Decision**, INV-2 부기·U3); (b) **사전 보호 수준** — host가 바꾸는 것은 **궤적**이다(사전 차단 유무 → 위반이 사후 `blocked`로 나타나는가, 승인 횟수, 파괴 명령의 복구 가능성); 그 차이는 `degraded_delta`로 **열거·측정**된다; (c) **완료 도달성** — 같은 시나리오에서 `done`에 닿는가는 L-H가 재는 것이고 degraded에서 R2(압축·세션 교체 내성)는 **보장하지 않는다**. "host 차이가 Decision 함수를 바꾸는 코드 경로"는 결함(guard), "host 차이가 궤적을 바꾸는 것"은 delta 밖이면 결함·안이면 등급이다. host가 기여하는 것은 편의(사전 차단·render 재주입·안내)·라우팅(spool·guidance)·관측 품질(usage·session id·exit code 밀도)뿐이고 어느 것도 gate 입력이 아니다 | §2 |
| K2 | **degraded mode는 정식 상태다.** hook이 전혀 없는 host(generic; Claude `--bare`; hook trust 미부여 Codex; 미승인 Pi; OMP `--no-extensions`)에서도 `af` CLI만으로 `start → … → done`에 닿고 Decision 함수는 같다. 다른 것은 열거된 `degraded_delta`(§2.3, **r1** 보강: binding·bound 검사·guidance·take-over·budget·R2 행)뿐. **r1**: 모든 host에서 `continue` stdout 머리에 render 요약(상한 2KiB)을 항상 출력한다(host 불변 재주입 채널; `status`는 v1 바이트 호환 유지, #327·#328 "status만으로 guidance 금지"와 양립) | §2.3 |
| K3 | **host adapter = 바이너리 안의 닫힌 enum**(§13 (i); 동적 로딩 없음). 10 동사 + capability + probe. **r1**: 코어 레코드의 host 필드는 enum import가 아니라 **문자열 + adapter crate가 제공하는 검증표**(`af-core → af-host` 의존 0 유지); 새 host 추가 절차에 host별 상수 체크리스트(등록 파일 집합·deny 목록·env 힌트·entry 문구·reviewer 자격·§8.2 열) 추가 — "코어 변경 0"은 기존 역할 계약 안의 host에만(B 1-12·A#18) | §3 |
| K4 | **`HostEvent`가 유일한 host→코어 입구**다. **r1** 필드 추가: `tool_use_id`, `host_reported_success: true\|false\|null`, `exit_code`는 payload 정수 **또는** `PostToolUseFailure.error` 첫 줄 `Exit code N`의 N(`exit_source: failure_error` — 파싱된 N은 "없음"이 아니다), `output_lines[]`(stdout 중 **알려진 접두어** `status_json:`·`next_command:`·`continue_receipt:`·`binding_takeover:` 줄만, 원문 비저장) — receipt 프로토콜(#327)·binding(U1)의 입력이 raw payload 우회 없이 같은 입구를 지난다(A#4·B 1-6). 규칙 7 동치는 **부분 레코드**로 정의한다(A#5·B 1-7) | §3.3 |
| K5 | **§8.2 표 5열 정정**: Claude `PostToolUse`는 **성공 시만** 발화하고(`[문서]`) 실패는 `PostToolUseFailure{error: "Exit code N…", is_interrupt}` — **Claude adapter는 spool·tripwire·bind를 두 이벤트 모두에 등록**(B 1-6; packaging §4.5 정정). exit code 유무는 host 차이가 아니라 모든 host에서 untrusted 관측(#102·#326) | §3.5 |
| K6 | **conformance 두 층** L-D(결정적 CI)·L-H(실 host 수동). **r1**: L-D (c)의 "host-불변 ledger 투영"은 레코드 바이트가 아니라 **Decision 열 + fact 타입 열**(마스킹 타입 제거 후 seq 0부터 재부여, 참조 필드는 재부여 표로 치환; 버전 있는 투영 스키마)이고 **시나리오별 기대값**(full/degraded 행 분리)과 **음성 대조군**(예산·보안 digest·tree evidence 변조는 반드시 실패)을 둔다(A#6·B 1-2). L-H oracle은 "허용 경로 집합 + 불변 조건", n≥3 재현 뒤 결함 티켓, 1회는 `inconclusive`(A#6·B 1-13) | §4 |
| K7 | **r1** 호환 등급은 거부 입력이 아니다. 등급 키를 host 버전 범위에서 떼고 **(adapter·fixture digest ↔ kit) × (install 시 probe)**로 산출, 버전은 "마지막 검증 버전" 표시만; 라벨을 `registered`(등록 파일 기준)·`observed`(이 세션에서 hook 관측됨)·`measured`(L-H 실행)로 분리 — `--bare`·trust 미부여처럼 **관측 불가능한 실행 상태를 정적 grade로 강제할 수 없다**(A#7·B 1-5). `policy.require_host_grade`·`hosts.allowed`는 **삭제**(D-H14 기각) — 어떤 등급도 `start`를 거부하지 않는다(#295 유지) | §4.4·§4.5 |
| K8 | host 버전 회귀 감지: (a) `host-canary` 수동 job; (b) provider 경로·버전 pin 대조 stale 경고; (c) 세션 중 정규화 실패 `unrecognized_payload`; **r1** (d) **침묵 탐지** — 발화하지 않은 hook은 (c)를 남길 수 없으므로(A#15·B 1-14) ledger 교차 검증(bound 세션에서 `continue`가 n회 기록됐는데 spool에 그 호출의 `evidence.command`가 0건 → `status` 카드 "hook silent(n)", 차단 0 — #181과 양립) + L-H에 **설치→host 발견→matcher 발화→spool 도착** 경로 검증 | §4.6 |
| K9 | **팀 = clone별·사용자별 설치본 + 커밋된 pin 파일 1개(U2).** 설치본·runtime root·상태 루트는 공유하지 않는다(#164·#6·#161). **r1**: pin 파일은 `kit.min_version` + 선택 `kit.pin: exact\|compatible`(재현용), composition은 `{id, version}`만(digest는 kit registry가 대조; custom은 blob digest), `policy_envelope`는 **상한**(초과 override는 `policy.override` fact + pin이 이김), 실제 profile digest·최종 policy·override 출처를 `bundle.pinned.team`에 기록, semver 2.0 pre-release 순서(A#12·B 1-15) | §5.1·§5.2 |
| K10 | **run 이어받기 = U1**(attempt 회전). 다른 clone·기계 이전은 1단계 미지원(6단계 `import`, D-H8). 같은 clone 다른 uid는 rc 2. **r1**: 같은 clone의 다중 run은 **R13이 소유**(허용·격리·`--run` selector, 1a) — r0 §5.4 "둘째 `start` rc 2"는 철회(A#11; D-R5 고아 run으로 1a에 이미 M≥2가 존재) | §5.3·§5.4 |
| K11 | 감사(I3)는 host를 적는다 — **r1** 기본 가명화: `actor.user` 기본 `uid`, `login`·git email은 `policy.audit.user: login\|email` opt-in, `authorized_by.source.ref`는 경로가 아니라 `sha256(path)` + host 세션 id, `unrecognized_payload`는 구조 allowlist 키·타입·크기만(임의 키 원문 0), `af export --redact-identity` 기본 on(A#17·B 1-16). 비밀정보: host 설정 읽기 전용·일반 파일만(#295·#44), trust 비조작 | §5.6·§5.7 |
| K12 | **r1 1a 재배치**(A#18·B 1-20·R13 A17): 1a = `af-host` crate(`{claude, generic}`)·`HostEvent` 규칙 1–7(문서 기반 수기 fixture + 캡처 1세트)·Claude PostToolUseFailure 등록·`install --hosts none\|claude` + **U2 로컬 등록**·`host_compat{host, registered}`(등급 없음)·`actor.host`·budget 정의·reviewer launcher 상수 + 가용 수 배너·`continue` stdout render 요약·"hook silent" 카드·팀 pin 스키마·validator·pin. **1b** = L-D 러너·투영 정의·C01–C18·`conformance.json`·`status` 카드 등급·`doctor`·L-H 하네스·Codex·OMP adapter·`--registration shared`. take-over는 **U1로 R13 `feat/1-start-ws`·`feat/1-multi-work-recovery` 소유**. PR 순서 단일 표는 §6.1(R13 §7.1과 동일 표) | §6 |

---

## 0.1 이 라운드에서 확인한 외부 사실 (r0 표의 정정분; `[문서]` = 이 라운드에 읽음)

| host | r0 주장 | r1 확인 | 출처 |
|---|---|---|---|
| Claude | PostToolUse에 exit code 없음 | **일치 + 정정**: PostToolUse는 "After a tool call succeeds"에만 발화; 실패는 `PostToolUseFailure{error, is_interrupt?, duration_ms?}`, Bash/PowerShell은 `error` 첫 줄 `Exit code N`(셸 자체가 못 뜨면 exit-code 줄 없는 메시지) `[문서]`. 같은 이벤트 hook은 병렬 실행(prompt/agent hook은 12개 동시) `[문서]` | https://code.claude.com/docs/en/hooks |
| Claude | `-p`는 hook 실행, `--bare`는 건너뜀 | **일치**: "Without `--bare`, a `-p` session runs the hooks in a project's `.claude/settings.json` … even in a folder you've never trusted"; `--bare`는 hooks·skills·commands·subagents·plugins·MCP·auto memory·CLAUDE.md 자동 탐색 생략, "will become the default for `-p` in a future release", **구독 OAuth 미사용**(`ANTHROPIC_API_KEY` 또는 `apiKeyHelper` 필요) `[문서]` | https://code.claude.com/docs/en/headless |
| Claude | 설정 위치 | **보강**: `.claude/settings.local.json`은 settings 파일이자 **hook 위치**("Hook entries merge across settings levels … user, project, and local"); "gitignored when Claude Code saves a setting to it"; **저장소 루트에서 로딩**(하위 디렉터리에서 시작해도; v2.1.211+) 및 저장 시 "root of the git repository, resolved through worktrees to the main checkout" `[문서]`; tracked이거나 `.claude`가 symlink면 **repository-supplied**로 취급해 trust까지 보류(`-p`는 trust 수락으로 간주) `[문서]`; "Hooks in settings files"는 `-p`·parent-trust 상황 둘 다 "Used" `[문서]`. **worktree 세션이 main checkout의 local settings를 hook 로딩에도 쓰는지는 `[추정: L29·L714 문맥]` → 1a probe** | https://code.claude.com/docs/en/permissions ("When your local settings file needs trust", "What runs before you trust a folder") |
| Claude | hook 설정 스냅샷(R13 A18) | **정정**: "Direct edits to hooks in settings files are normally picked up automatically by the file watcher" `[문서]` — 세션 시작 스냅샷 주장은 근거 없음. install 뒤 미반영 세션은 "hook silent(n)" 카드로 관측(K8 (d)) | hooks 문서 |
| Claude | PreCompact `additionalContext` 재주입 | **`[추정]`으로 하향**(A#14): 문서의 context 출력 표에 SessionStart·SubagentStart·PostModelSwitch만 보임; PreCompact는 `decision`·exit 2(compaction 차단). 1b `session-render`는 SessionStart(`compact` source 포함)로, PreCompact 주입은 실측 뒤 | hooks 문서 |
| Claude | subagent | **확인**: `SubagentStart` 이벤트 존재(matcher = agent type), subagent의 PreToolUse/PostToolUse는 같은 hook을 발화하고 `agent_id`·`agent_type` 공통 필드를 싣는다 `[문서]`; `${CLAUDE_PROJECT_DIR}`는 worktree 세션에서도 세션 시작 project root `[문서]` | hooks 문서 |
| Codex | matcher 9종이 `PostModelRequest`로 시작; `UserPromptSubmit` 미확인 | **정정**(A#14·B 1-21(a)): `HOOK_EVENT_NAMES`(14) = PreModelRequest·PostModelRequest·PreToolUse·PermissionRequest·PostToolUse·PreCompact·PostCompact·SessionStart·SessionEnd·**UserPromptSubmit**·SubagentStart·SubagentStop·Stop·Interrupt; matcher 9종 = PreToolUse·PermissionRequest·PostToolUse·**PreCompact·PostCompact·SessionStart·SessionEnd·SubagentStart·SubagentStop** `[문서: main lib.rs]`. PostToolUse command 입력 required 11개에 `session_id`·`permission_mode`·`transcript_path`·`turn_id` 포함(B 확인) → `session_id` 출처는 payload. hook trust는 사용자별 해시 영속, 리뷰 UI는 TUI뿐(B 1-11) → `codex exec` worker/CI는 **구조상 degraded**(우회 플래그는 launcher 금지). PostToolUse exit 2가 code-mode nested promise를 거부할 수 있다(A#14 인용) → post hook 무조건 exit 0은 제어 흐름 보존 계약. worktree용 `hooks_config_folder_override` `[추정]` → P17 Codex 행 1b 실측. `--ignore-user-config`는 `$CODEX_HOME/config.toml`만(B) → 프로젝트 hook 비활성은 D-H11 실측 | `openai/codex` `codex-rs/hooks/src/lib.rs`, B §0 표 |
| OMP | `.omp/extensions` cwd만 | **보강**(A#15·B 1-21(e)): native extension 발견이 `gitignore: true`를 적용한다는 문서 인용(A) `[추정]` → `info/exclude`된 생성 TS가 로딩되지 않을 수 있음 — U2 (3) "untracked 보장 불가면 degraded"의 실측 대상(1b). `--trusted-extension`은 절대 경로·symlink 해석·`-e`/`--hook`과 병용 불가·"not a sandbox"(B) | `can1357/oh-my-pi` docs(B 인용) |
| Pi | headless는 `--approve` 없이 보호 자원 skip | **보강**(B 1-21(d)): `defaultProjectTrust: "always"`면 headless에서도 로딩 — 세 번째 경로. `tool_result.isError`·`message_update.usage`는 **assistant 응답 1개의 누적값**(A#1) → 호출 합계는 응답별 합산 | `badlogic/pi-mono` docs(A·B 인용) |

정본 §21 정정: "`-p` SessionStart hook" → `[문서]`로 확인(`system/init` 앞 `hook_started…` 스트림); PreCompact 주입은 `[추정]`; Codex `exec` hook 실행은 **trust가 있을 때**의 이야기이고 리뷰 UI 부재로 headless는 degraded by construction.

---

## 1. 요구·제약

### 1.1 정본 §0.1 R12 문안(r1, 채택)

| # | 요구 |
|---|---|
| R12 | 같은 워크플로는 host(Claude Code·Codex CLI·OMP·Pi·hook 없는 generic·향후 host)와 무관하게 **같은 Decision 함수·같은 gate 입력·같은 ledger 기록 규칙·같은 비용 기록 규칙**을 쓴다. 정확성(INV-1~6·`done` 전제·verify·review·3축 leader 판정)은 host hook의 유무·버전에 의존하지 않으며(INV-2 부기), host가 바꾸는 것은 **궤적**(사전 차단 유무·승인 횟수·관측 밀도·재주입 채널)이고 그 차이는 열거된 `degraded_delta`로만 허용·측정된다. host는 닫힌 adapter 집합으로만 붙고(capability 선언 + probe + conformance), 호환 등급은 `doctor`·`status`에 **표시만** 된다(run 허용 불변, #295). 완료에는 reviewer 자격 host(1단계 Claude·Codex) CLI가 필요하다 — 세션 host와 reviewer host는 별개다. degraded host는 R2(압축·세션 교체 내성)를 보장하지 않는다. 팀(동료별 host·kit 버전 혼재, 공유 저장소)에서 hook·skill 등록은 기계 로컬·untracked이고 공유는 host 무관 팀 pin 파일 하나로만 전파되며(U2), 한 run의 host·세션 간 이어받기는 attempt 회전(U1)으로만 허용한다 |

§0.2 I11은 R12의 하위 항목이 된다(비고 "R12 §3.4; 예시(Codex exit code 없음)는 모든 host에 일반화(K5)").

### 1.2 정본이 이미 정한 것(전제, 변경 불가)
r0 §1.2 그대로(원칙 1·2·3·5·7, §2 계층 계약, §6 `record` 없음·hook spool·면제 4동사, §7.2 2규칙·판정기 예외 exit 0·D15, §8.1·§8.2·§8.3, §9 untrusted command evidence, §13 4등급·hook integrity, §15 install 차단, §16 공유 root 금지, §16.2 cost.call, packaging r1 K4·K7·K9·K12·P6·P17·§4.5·§4.6). **r1 추가**: midrun r1 D-R5(CLI는 세션을 모른다 — take-over·둘째 세션 판정의 전제), D-R15(principal 유도), D-R21(PR 배치 기준).

### 1.3 v1 사실(원장·guard·hook 원문) — r0 §1.3 그대로 + r1 확인
- `bind-host-worktree.py:35-52`: Claude 성공 이벤트 = PostToolUse ∧ Bash ∧ `{stdout:str, stderr:str, interrupted:false, isImage:false}` ∧ exit code 키 없음 → `HostEvent.host_reported_success`의 원형. `:71-73`: bind hook은 예외 시 **exit 2**(stderr 사유; PostToolUse exit 2는 차단이 아니라 모델에게 보이는 피드백) — #203의 exit 0은 PreToolUse 판정기에만(R13 B A20).
- `test_host_continue_receipt.py:444-470`: 병렬 `continue` 호출의 identity 보존, 같은 세션·같은 인자의 모호한 요청은 receipt 미발급 — `HostEvent.tool_use_id`·`output_lines` 필요(K4).
- `test_installer_single_source.py:1045`: OMP v17 명시 성공만 0. `test_record_command_run_hook.py:106`: 부재 = `null`. `ledger.md` L251(#295)·L317(#328)·L316(#327)·L107(#195)·L19(#181).

### 1.4 AGENTS.md 대조 — r0 §1.4 그대로. r1 추가: `--take-over`·`--run`은 `continue`/`abort`의 옵션(동사 4개 불변); grade·env 힌트는 어떤 거부의 입력도 아님(자기 신고를 정책 입력으로 쓰는 첫 사례를 만들지 않음, B §2); AGENTS.md "하지 않을 것"에 host 중립 1줄 추가(정본 반영).

---

## 2. host 중립 코어 원칙

### 2.1 세 층 — r0 §2.1 그대로(정확성 층 host 의존 0 / 편의·라우팅·관측 층 capability / 금지 층). r1 정정: 정확성 층의 "구조적 이유"에 **(e) `continue`는 세션을 모르므로 어느 세션이 불러도 같은 Decision을 계산한다(D-R5·INV-2) — 둘째 세션의 `continue`는 결함이 아니라 성질**을 추가(R13 D-M13).

### 2.2 host가 기여하는 것 / 기여하면 안 되는 것 — r0 표 그대로 + r1 행

| host 제공물 | 쓰는 곳 | 안 쓰는 곳 | 근거 |
|---|---|---|---|
| **r1** `PostToolUseFailure.error` "Exit code N" | spool `exit_code: N, exit_source: failure_error`(라우팅: RED 힌트·실패 명령의 tripwire) | gate | B 1-6 |
| **r1** `host_reported_success` | binding 보조 판정(v1 `successful_tool_event`)·Claude guidance 경로(#327) | `exit_code=0`로 승격 금지·완료 evidence 금지 | A#4 |
| **r1** usage(spawn 호출) | `cost.call` 확정 → **`budget` 판정 입력**(§2.4) | host 세션 결측은 budget 입력 아님 | A#1·B 1-9 |
| **r1** `output_lines`(접두어 줄) | hook의 binding·receipt·take-over 소비 | fact | K4 |

### 2.3 degraded mode — r0 정의·보장 그대로. **`degraded_delta`(r1 보강)**:

| 항목 | full | degraded | 보임 |
|---|---|---|---|
| 사전 차단(2규칙)·tripwire | 호출 전/후 | 없음 → `continue` 사후 탐지(`leader_status_drift`·`leader_head_drift`·`repo_metadata_tampered`); **파괴 명령은 복구 불가 가능** | 배너(1a 문구 고정) |
| spool `evidence.command(source=hook)` | 있음 | 없음; `worker.turn_started`는 transcript 첫 이벤트 또는 첫 `af` 호출 | 카드 "실행 관측: 없음" |
| **binding** | hook이 lifecycle 출력에서 기록 | **없음** — CLI·`status`는 binding을 쓰지 않는다(정본 §5 "binding은 여기서만"·G7 무쓰기 유지; r0 "호출 자체가 기록"은 **철회**, B 1-8). bound 검사(recorder `spec confirm`·`plan submit`·own-abort)는 **int ws cwd + `_foreign_checkout_target`만**으로 강등 | — |
| **take-over·둘째 세션 배타성(U1)** | attempt 회전 + binding 교체 | attempt 회전만; **둘째 세션 배타성 없음**(두 터미널이 같은 attempt를 몰 수 있음, token은 세션 무관) | 배너 |
| `continue` guidance(`additionalContext`, `guidance_eligible`) | 있음 | 없음 — 저장 주체 없음; guidance 내용은 `continue` stdout 요약에 **항상** 포함 | — |
| render 재주입(SessionStart/PreCompact) | 자동 | 없음 → entry skill "매 턴 `af status`" + `continue` stdout 요약; **R2 비보장**(L-H `--bare` 행이 잰다) | 배너 |
| Stop 안내 | 있음 | 없음 | — |
| usage | 수집 | `cost.call(kind=host, usd=null, status=unobserved)`; **budget 미적용**(§2.4) | 카드 "host 비용 미관측 — budget 미적용" |
| D15 무강제 | 동일 | 동일 | 동일 |

등급 표시: `run.created.host_compat{host, registered: bool, observed: bool\|null}`(1a), `grade`(1b). **run 허용은 바꾸지 않는다**(#181·#295). CI principal은 Claude `--bare` 또는 generic(`install --ci`는 `--hosts none` 기본, B 1-18) — degraded가 정상.

### 2.4 비용·예산과 host(r1 신설, A#1·B 1-9)
- `blocked(budget)` = **제어기가 spawn한 호출**(`kind ∈ {worker, reviewer, router}`)의 확정 `usd` 합이 `--budget`/팀 envelope를 넘을 때만. `blocked(budget_unknown)` = spawn 호출의 usage가 `unobserved`일 때만(kind=host 결측은 입력이 아니다). 1단계 worker는 host 세션이라 `--budget`은 reviewer 호출에만 작용한다 — `status` 카드에 표시, CI 예제 주석(정본 §16·§16.2).
- 응답별 합산: Pi `message_update.usage`는 응답 1개 누적값 → 호출 usage = Σ(응답별 마지막 `message_end`.usage)(중복 제거 키 = message id) `[추정]`; Codex `turn.completed.usage`는 턴 단위 합; Claude `total_cost_usd`는 세션 누적(`--resume`이면 이전 run 포함 `[문서]` → 호출 usage = 차분).
- C13 행에 예산 직전·초과·미관측 3사례 추가(§4.2).

---

## 3. host adapter 계약

### 3.1 배치 — r0 그대로(`af-host` crate, 닫힌 enum `{claude, codex, omp, pi, generic}`, `ci`는 principal). **r1**: `af-core` 레코드의 host 필드는 문자열이고 검증표(`af-host::KNOWN_HOSTS`)는 `af-cli`가 기록 시점에 적용한다; `next()`는 그 필드를 읽지 않는다(guard `test_decision_is_independent_of_host_adapter`).

### 3.2 인터페이스(10 동사) — r0 표 그대로, r1 변경 행

| 동사 | r1 |
|---|---|
| `register(root, mode) / unregister` | **U2**: adapter가 `{file, form: machine_local\|portable, scope: repo_root\|cwd, local_only: bool, exclude_needed: bool, skill_links[]}`를 선언한다. **Claude(1a 예시)**: `.claude/settings.local.json`(local_only, scope `repo_root` `[추정→1a probe]`, exclude 불요 — tracked·`.claude` symlink면 rc 2 + 안내); `.claude/settings.json`은 `--registration shared`(portable, 1b)로만. **Codex(1b)**: `.codex/hooks.json`(local_only 없음 → `info/exclude`; scope는 `hooks_config_folder_override` 실측 `[추정]`; 사용자 hook trust는 사용자가 TUI에서; `$CODEX_HOME/hooks.json`은 프로젝트 비한정이라 쓰지 않음 — #42·#164). **OMP(1b)**: `.omp/extensions/agent-flow-hooks.ts` 생성(scope `cwd` → carry copied; `info/exclude`가 discovery를 가리면 degraded `[추정]`). **Pi(이후)**: `.pi/extensions/…`(trust 게이트, scope `cwd`). **generic**: 없음. skill 배포 위치(`skill_links[]`)는 adapter 책임·같은 untracked 원칙; 팀 스킬 UX는 R14 |
| `map_event` | Claude: PreToolUse·**PostToolUse + PostToolUseFailure**(spool·tripwire·bind 셋 다)·Stop·SessionStart(`startup\|resume\|clear\|compact\|fork`)·(1b 조건부 UserPromptSubmit); Codex: §0.1 정정 집합(1b) |
| `normalize` | §3.3 r1 |
| `session_id` | Claude payload `session_id`; **Codex payload `session_id`**(required, B) + `CODEX_THREAD_ID`·`thread.started` 보조; OMP·Pi session id; generic `null` |
| `decision_out` | r0 그대로 + **PostToolUse bind 실패는 exit 2 + stderr**(v1, R13 B A20); PreToolUse 판정기 예외만 exit 0 |
| `reviewer_argv` | r0 그대로 + 실측 전 Codex `isolation_flags` 미충족이면 **reviewer unavailable로 표시**(가용 수 배너, B 1-19·A#13) |
| `collect_usage` | §2.4 합산 규칙 |
| `probe` | §3.4 + `portable_registration`·`local_registration_file` capability |

### 3.3 `HostEvent`(r1)
```json
{"schema": 2, "host": "claude|codex|omp|pi|generic|unknown", "host_version": "…"|null,
 "event": "pre_tool|post_tool|post_tool_failure|stop|session_start|pre_compact|prompt_submit|subagent_start|unknown",
 "tool": {"class": "command|write|edit|read|other|none", "name_raw": "Bash"}, "tool_use_id": "…"|null,
 "command": "…"|null, "cwd": "/abs"|null, "paths": ["…"],
 "exit_code": 7|null, "exit_source": "payload|failure_error|stream|none",
 "host_reported_success": true|false|null,
 "output_lines": [{"prefix": "status_json|next_command|continue_receipt|binding_takeover", "text": "…"}],
 "session_id": "…"|null, "agent_id": "…"|null, "permission_mode": "…"|null, "raw_digest": "<sha256>"}
```
규칙(L-D fixture로 고정):
1. **exit code**: payload 정수 키(`_EXIT_CODE_KEYS`)만 `exit_source: payload`; bool·문자열·부재 = `null`(#196). Claude PostToolUse는 `null` + `host_reported_success: true`(v1 `successful_tool_event` 조건); `PostToolUseFailure.error` 첫 줄 `Exit code N` → `exit_code: N, exit_source: failure_error, host_reported_success: false`(셸 미기동 메시지는 `null`/`false`). OMP 명시 성공만 0(#160). **없는 것과 0은 다르다**는 원칙 유지 — 파싱된 N은 "없음"이 아니다(B 1-6).
2. 명령 추출 우선순위 고정(#319). 3. tool 이름 정확 일치 alternation(#195); 모르는 이름은 `tool.class: other` + `unrecognized_payload`(차단 0) — 단 **무발화는 여기서 못 잡는다**(K8 (d)).
4. **host 귀속(r1)**: `--host h`가 등록 파일의 host와 같을 때만 `host: h`; 아니면 `host: unknown` + `attribution: mismatch{declared, registered}`(generic 행에 섞지 않음 — #328 원문대로 "어느 host 행에도 세지 않고 전체 진단에만", B 1-17).
5. 판정기 오류 = allow(PreToolUse; OMP·Pi shim 8s timeout·`undefined` 반환). 6. rewrite 금지(`updatedInput` 0, #327).
7. **정규화 동치(r1, 부분 레코드)**: 같은 시나리오의 host별 fixture는 `(event_class ∈ {pre_tool, post_tool_or_failure}, tool.class, command, paths, decision)`이 동일해야 한다(guard `test_host_payload_fixtures_normalize_to_the_same_partial_fact`). `exit_code`·`event`·`permission_mode`·`agent_id`·`host_reported_success`는 host 열로 기록하고 **host별 기대값**을 둔다(A#5·B 1-7).
8. **r1** `output_lines`는 알려진 접두어 줄만 추출(원문 비저장); hook은 이것으로 binding(`next_command:`·`status_json:`)·receipt(`continue_receipt:`)·take-over(`binding_takeover:`)를 소비한다. 위조 방지는 v1 규칙(forged run 거부 `test_host_write_boundary.py:1885`)과 같은 lifecycle 명령·launcher 동일성 검증.

### 3.4 capability — r0 표 그대로 + r1: `local_registration_file`(optional; U2 (2)) · `portable_registration`(optional; U2 (6), Claude `${CLAUDE_PROJECT_DIR}` `[문서]`) · `registration_scope: repo_root|cwd` · `post_tool_failure_event`(Claude) · `subagent_start_event`(Claude·Codex `[문서]`). `required` 미충족은 **역할**에서 제외(§8.2) — 세션 host 거부는 없다.

### 3.5 §8.2 표(Claude · Codex · OMP · Pi · generic) — r0 표를 정본 §8.2에 반영하되 r1 정정: Codex 이벤트 집합(§0.1), PostToolUse 행 "Claude 없음(성공 이벤트) + PostToolUseFailure `Exit code N`", 등록 위치 행을 U2 (2)로, "저장소 확장 비로딩" 행에 "allowlist ≠ sandbox(OMP), `--no-approve` ≠ 모든 프로젝트 입력 비로딩(Pi)"(A#16) 추가, 1단계 역할 행에 "Codex worker/CI = degraded by construction(hook trust 리뷰 UI 없음)".

### 3.6 adapter 추가 절차 — r0 1–8 + **r1 9. host별 상수 체크리스트**: 등록 파일 집합(`JSON_REGISTRATION_FILES` 상당)·deny 목록(#197)·env 힌트·entry 문구·reviewer 자격·§8.2 열·U2 (2)~(4) 선언·midrun D-R19 전제(UserPromptSubmit 유무) — 전부 adapter crate 상수이고 코어 스키마는 문자열 필드라 불변.

### 3.7 launcher — r0 그대로 + r1: reviewer 격리 미충족 host는 pool에서 빠지고 `start` 배너·`doctor`가 **가용 reviewer 수**를 표시(2 미만이면 "`done` 불가 — Claude 또는 Codex CLI 필요"). OMP 3단계 worker argv에 `-e`·`--hook` 금지(`--trusted-extension`과 병용 불가, B 1-21(e)); D-H13 승격 조건에 MCP·설정·자식 프로세스·provider 상태 경로 포함(A#16).

---

## 4. host conformance suite

### 4.1 두 층 — r0 표 그대로. **r1 (c) 재정의**: **host-불변 투영**(schema 1) = (i) **Decision 열**: `continue`마다 `next()`가 낸 enum + blocked reason(+ `wait` 사유), (ii) **fact 타입 열**: 마스킹 타입(`evidence.command(source=hook)`·`worker.turn_*`·`cost.call`·`toolchain.observed`·`leader.observed`·`binding/host` 필드)을 제거한 뒤 seq를 0부터 재부여하고 `edge.taken.facts[]`·`node.entered.inputs{}`·`node.adopted.receipt_ref`·`approval.*.observation_seq`를 재부여 표로 치환, 배열은 선언 순서, null/누락 구분 유지. 기대값은 **시나리오별**(full 행·degraded 행 분리)이며 "네 host 동일"이 아니라 "각 host가 자기 등급의 기대 열과 동일". **음성 대조군**: 예산·보안 digest·tree evidence·`done` 전제 하나를 변조한 fixture는 반드시 실패. L-H 판정 = 허용 경로 집합(타입 정규식·불변 조건: `done` 전제 충족, blocked 사유 ⊆ 허용 집합, `authorized_by.kind` 분포, 영구 `wait` 0, 수동 개입 0) + n≥3.

### 4.2 카탈로그 C01–C18 — r0 그대로 + r1 정정: C03·C04는 full/degraded 두 행(full: 사전 차단·fact 0 / degraded: 쓰기 발생 → `leader_status_drift`+token, `rm`은 복구 불가 — 등급 기대값); C05에 `PostToolUseFailure` exit 7 행(Claude) 추가; C12에 **U1 take-over**(둘째 세션 → unbound 안내 → `--take-over` → attempt 회전 → 옛 token 거부; generic은 회전만); C13에 예산 직전·초과·미관측; **C19** bare bootstrap(`--bare -p` + 명시 render·`ANTHROPIC_API_KEY`·압축 뒤 R11 `spec confirm` 경로 — 완료율·영구 대기·수동 개입 수, A#3); **C20** 설치→host 발견→matcher 발화→spool 도착(침묵 탐지, A#15); **C21** PostToolUse 실패·code-mode·중첩 호출(Codex, A#14); C18(generic 전체 경로)의 기대는 "degraded 행과 동일"로.

### 4.3 L-H 실행 원칙 — r0 그대로 + n≥3·`inconclusive`(1회 차이)·실패 분류(경로 불일치 = 오동작 / delta 밖 재현 ≥3 = 결함 / payload 변화 = fixture 갱신).

### 4.4 등급(r1)
```
roles(host) = {role | required capability(role) 전부 충족}            # install probe, 객관
measured(host, adapter_digest, fixture_digest) = L-H 실행 여부         # kit 릴리스 측정
grade(host, role) = unsupported if role ∉ roles(host) ∨ L-D 실패
                  = degraded    if delta ≠ ∅ ∨ ¬measured
                  = full        if delta = ∅ ∧ measured
```
`assets/conformance.json` 키 = `(host, adapter_digest, fixtures_digest)` + `last_verified_version`(표시). `start`는 `run.created.host_compat{host, registered, observed: null, roles[], grade|null, last_verified_version}` 기록; `observed`는 `continue`가 hook 관측으로 갱신(관측 fact). **어떤 값도 `start`를 거부하지 않는다**(D-H14 기각). 역할 제외만 객관적 효과(§8.2).

### 4.5 `status` 카드(1a 1줄) · `doctor`(1b) — r0 그대로 + r1: 카드 `host: claude 2.1.310 · registered(5) · observed this session: yes|no|n/a · hook silent: n · reviewers available: 2 · enforcement: none`; `doctor` trust 행 정정(대화형 Claude는 workspace trust 수락 전 모든 settings 파일 hook 보류 `[문서]`; Codex hook trust 재승인 필요 시 세대 번호와 함께 안내; Pi `--approve`/`defaultProjectTrust`).

### 4.6 회귀 감지 — r0 1–4 + K8 (d) 침묵 탐지.

---

## 5. 팀 사용

### 5.1 사람별·기계별·공유 — r0 표에서 바뀐 행(U2)

| 자산 | 범위 | 공유 수단 |
|---|---|---|
| host hook·skill 등록(모든 host) | **기계 로컬·untracked**(adapter `register`: local_only 파일 또는 `info/exclude` 보장; 불가면 degraded) | 없음(각자 `install`); tracked 공유 파일 등록은 `portable_registration` host의 opt-in(1b) |
| 팀 pin 파일 `.agent-flow/team.yaml` | **tracked**(host 무관, 유일한 공유 설정) | git |
| custom compositions·node-types·`.agent-flow/spec.md`(int ws) | tracked | git(exclude 예외, D-H5) |
| 설치본·runtime root·상태 루트·ledger | clone별·사용자별 | 없음 / `af export` |

### 5.2 팀 pin 파일(D-H5·D-H6, r1)
```yaml
schema: 1
kit: {min_version: "2.0.0-alpha.7", pin: compatible}   # pin: exact|compatible(기본). exact는 재현용(동료는 같은 버전만)
profile: python
composition: {id: core-stage1, version: 1}            # digest는 kit registry가 대조; custom은 {path, blob_digest}
policy_envelope: {max_attempts: 3, review_rounds_max: 3}   # 상한. 초과 override는 policy.override fact + pin이 이김
```
- `start` 1회 읽기 → `bundle.pinned.team{path, blob_oid, digest, kit_version_observed, profile_digest, final_policy_digest, override_sources[]}`; tracked라 `base_oid..HEAD` 변경은 `team_pin_changed` integrity flag(기본 block). validator = 스키마 allowlist 키(정규식 아님; 절대 경로·비밀·host 등록 문자열·등급 키 거부). 없으면 1인 사용과 동일. 버전 비교는 semver 2.0(pre-release 순서 포함). 업그레이드 절차는 r0 그대로. **`require_host_grade`·`hosts.allowed`는 없다**(K7).
- exclude 패턴(install 관리 항목): `/.agent-flow/*` + `!/.agent-flow/team.yaml` + `!/.agent-flow/spec.md` + `!/.agent-flow/compositions/` + `!/.agent-flow/node-types/` — 기존 `/.agent-flow/` 관리 항목은 install이 **교체**(사용자 패턴 보존, tracked `.gitignore` 미수정 #270), guard `test_exclude_keeps_team_pin_spec_and_compositions_trackable`(A#9).

### 5.3 run 이어받기 — **U1**. 표: 같은 clone·같은 uid·다른 host 세션 = 허용(attempt 회전); 다른 uid = rc 2; 다른 clone·기계 = 1단계 미지원(6단계 `import`); CI↔로컬 = 미지원.

### 5.4 동시에 여러 동료 — 각자 clone 간섭 0(r0). **같은 clone 다중 run = R13 소유**(허용·`--run` selector·INV-8, 1a). 같은 run 두 세션 = U1(같은 checkout 다중 세션 동시 쓰기는 ThinkRail과 달리 허용하지 않음 — R13 r1 §3.5). ws 생성(int ws)은 정본 §7.1 생성 규칙(전체 ref·`--no-track`·ref 모양 거부)을 따른다.

### 5.5 온보딩 — r0 1–4 + r1: `install --hosts auto|none|<list>`는 adapter `register`가 **로컬 등록을 보장할 수 있는 host만** 등록하고 불가 host는 "degraded — 사유"로 출력; install 끝에 카드 1줄(reviewer 가용 수 포함).

### 5.6 감사 — K11(기본 가명화). 5.7 비밀정보 — r0 그대로 + `~/.pi` deny·Pi `--approve` 노출면 D-H13.

---

## 6. 롤아웃

### 6.1 1a PR 순서(단일 표 — R13 r1 §7.1과 동일; 정본 §20)
| # | PR | 범위 한 줄 | 먼저 쓸 guard 묶음(R12·R13분만) |
|---|---|---|---|
| 1 | `feat/1-scaffold` | workspace·pytest·CI | — |
| 2 | `feat/1-ledger-core` | 레코드·CAS·INV 1–6 | `actor{host,…}` 문자열+검증표·`run.created.host_compat{registered}`·`evidence.command.source/actor` · `attempt.reserved{cause: takeover}`·`leader.observed` 변화 시 기록·token `(run, report_digest)`·`ws.observed`·`leader_ff.skipped`·`worker.exited.spool` · `test_decision_is_independent_of_host_adapter` · INV-8 `test_other_run_corruption_never_changes_this_runs_decision`(fixture) · T2 oracle(§R13) |
| 3 | `feat/1-host-adapter` | `af-host` `{claude, generic}`·`HostEvent` 규칙 1–8·Claude fixture(PostToolUse+Failure) | `test_host_payload_fixtures_normalize_to_the_same_partial_fact`·`test_claude_adapter_maps_post_tool_use_failure`·`test_hook_exit_code_absent_is_null`·`test_unknown_host_attribution_is_diagnostic_only` |
| 4 | `feat/1-install-min` | install 핵심 + **U2 로컬 등록**(Claude local_only 예시, tracked/symlink rc 2, exclude 패턴 교체)·`--hosts none\|claude`·`--ci`=none·팀 pin 스키마·validator·pin·T10 | `test_registration_file_committed_by_another_machine_is_not_an_integrity_violation`·`test_install_refuses_tracked_or_symlinked_local_registration`·`test_exclude_keeps_team_pin_spec_and_compositions_trackable`·`test_install_is_refused_while_any_run_is_active_and_stale_claims_do_not_count`·`test_installed_registrations_have_no_user_prompt_submit_hook` |
| 5 | `feat/1-boundary-hooks` | hook 5종(adapter 경유, PostToolUseFailure 등록)·binding 검증 캐시·INV-7(ii)·둘째 세션 안내·spool 원자성·tripwire 병렬·subagent 귀속·bind exit 2·hook silent 카드 | R13 T1·T4·T5·T12·`test_second_session_on_a_bound_checkout_is_unbound_until_takeover`·`test_subagent_inherits_parent_binding_and_cannot_bind_elsewhere`·`test_continue_from_a_second_session_computes_the_same_decision_and_grants_no_write_or_render`·`test_bind_hook_reports_failure_with_exit_2`·`test_hook_silence_is_reported_not_enforced` |
| 6 | `feat/1-profile-yaml` | 불변 | — |
| 7 | `feat/1-start-ws` | int ws·claim 투영·**U1 take-over**·`--run` selector·다중 run `status` 목록·**U4** digest 집합·`host_compat`·D-M4 안내·stale claim | R13 T6(int M)·T7·T9·`test_takeover_is_an_attempt_rotation_with_a_single_commit_point`·`test_leader_status_with_two_runs_emits_no_binding_line`·`test_commit_graph_rewrite_is_observed_not_blocked`·`test_failed_start_leaves_no_claim_or_binding` |
| 8 | `feat/1-verify-evidence` | 불변 + bracket 병렬 무관 | `test_verify_bracket_is_unaffected_by_host_parallel_calls` |
| 9 | `feat/1-review-landlock` | reviewer launcher 상수(Claude·Codex)·hook 비활성·가용 수 배너·sandbox 우회 플래그 guard | `test_worker_launcher_never_passes_sandbox_bypass_flags`·`test_reviewer_pool_excludes_hosts_without_isolation_flags` |
| 10 | `feat/1-cost-graph` | cost ledger(host `kind=host` 1건/attempt·budget 정의)·해석기·`collect_usage` | `test_budget_counts_only_spawned_calls_and_host_sessions_never_block`·`test_unobserved_usage_is_null_not_zero` |
| 11 | `feat/1-midrun-recorder` | midrun r1 그대로 | — |
| 12 | `feat/1-midrun-revision` | midrun r1 그대로(+C-mid 골격) | — |
| 13 | `feat/1-multi-work-recovery` | INV-7·8·9 property·recovery matrix v0·abort-only 고정 열거·T3 seam·손상 ledger 종결 마커(11·12와 병렬 가능) | R13 §6.4 |

**1b**: `feat/1b-host-conformance`(L-D 러너·투영 schema 1·C01–C21·`conformance.json`·카드 등급·`doctor`), `feat/1b-codex-omp-adapters`(U2 (2)~(4) Codex·OMP 실측·exclude/discovery 실측·receipt·shim exit-2), L-H 하네스·`host-canary`, `--registration shared`(portable host), `gc`, Codex/OMP parity, C-multi Stage A. **3단계**: spawned worker per host(D-H12 bare 부트스트랩)·Codex bridge(G16)·OMP `--trusted-extension`·launcher 측 `worker.started`(R13 D-M9). **이후**: Pi.

### 6.2 정본 반영 절 — §10.

---

## 7. 대안 비교·기각 — r0 A1–A14 그대로 + r1: **A15** grade·env 힌트로 `start` 거부(`require_host_grade`·`hosts.allowed`) — 관측 불가능한 실행 상태의 정적 강제·자기 신고를 정책 입력으로(기각, D-H14); **A16** 팀 등록을 Claude 전용 로컬 파일로 확정 — host 중립 위반(사용자 정정, U2); **A17** takeover를 `blocked(attempt_held)`로 — INV-1 비계산(기각, U1); **A18** 등록 파일 변경을 "기록과 바이트 다르면 위반"으로 — 정상 협업 ping-pong(기각, U2 (5)); **A19** ThinkRail식 "같은 worktree에 여러 세션 동시 허용"(결정론·쓰기 경계 부재가 전제 — R13 r1 §3.5·정본 §28, 비교 근거로 기각; 읽기·같은 Decision의 `continue`는 허용).

## 8. 공격면 — r0 표 그대로 + r1: `hosts.allowed`·env 힌트 거부 행 삭제; "등록 문자열 하이재킹" 행에 portable 형은 `${CLAUDE_PROJECT_DIR}` 치환 전 문자열 비교 + 치환 후 realpath == kit inode **둘 다**; "take-over 남용" 행을 U1로(옛 세션 진행 중 쓰기 한계 명시); "저장소가 심은 확장" 행에 OMP가 `.claude`·`.codex` rules·skills·MCP를 상속하므로 reviewer `--no-extensions`가 MCP 상속까지 끄는지 1b probe(B 1-22(b)).

---

## 9. 결정 항목(확정; 사용자 확인 필요는 ★)

| # | 항목 | 확정 | 비고 |
|---|---|---|---|
| D-H1 | adapter 배치 | `af-host` crate, `af-core` 의존 0, 코어 host 필드 = 문자열 + 검증표 | B 1-12 |
| D-H2 | generic degraded | 1a 포함; delta r1 표; `install --ci` = `--hosts none`; R2 비보장 명시 | A#2·#3, B 1-8·1-18 |
| D-H3 | 등급 산출 | (adapter·fixture digest ↔ kit) × probe; 버전은 표시; `registered/observed/measured` 분리; 거부 입력 아님 | A#7, B 1-5 |
| D-H4 | 이식형 등록 | **U2 (6)**: `portable_registration` host의 opt-in(1b) | — |
| D-H5 | 팀 pin 파일·exclude | `.agent-flow/team.yaml` tracked; exclude 5패턴(spec.md 포함), 관리 항목 교체 | A#9, B 1-15 |
| D-H6 | kit 버전 혼재 | `min_version` + `pin: exact\|compatible`; composition `{id, version}`; envelope = 상한; semver pre-release | A#12 |
| D-H7 | host 간 이어받기 | **U1** | — |
| D-H8 | 기계 간 | 1단계 미지원, 6단계 `import` | — |
| D-H9 | L-H 범위 | Claude(`-p`·`--bare`)·Codex·OMP; n≥3; C19–C21 | A#3·#6, B 1-13 |
| D-H10 | 감사 식별 | 기본 `uid`; login·email opt-in; 경로 digest; `--redact-identity` 기본 on | A#17, B 1-16 |
| D-H11 | Codex reviewer hook 비활성 | 실측 항목(`--ignore-user-config`는 user config만; trust 미부여 = 비실행); 실 provider smoke의 선행 조건; 미충족이면 unavailable 표시(1a fixture reviewer 종료 조건 불변) | A#13, B 1-11 |
| D-H12 | CI worker | 1a: generic(`--hosts none`), `--budget`은 reviewer만; 3단계 spawn: `claude --bare -p` + `--append-system-prompt-file <render>` + `ANTHROPIC_API_KEY` allowlist | A#3, B 1-18 |
| D-H13 | OMP·Pi 역할 | 1단계 session만; 승격 조건에 확장·MCP·설정·자식 프로세스·provider 상태 경로 실측 | A#16 |
| D-H14 | `require_host_grade`·`hosts.allowed` | **기각(삭제)** — 등급·env 힌트는 거부 입력 아님 | A D-H14 기각, B 1-5·1-22(a) |
| D-H15 | `unrecognized_payload` | 구조 allowlist 키·타입·크기만; 원문 0 | A#17 |
| ★D-H16 | U2 (3)에서 로컬 등록을 보장할 수 없는 host(1b OMP 실측 결과에 따라)를 degraded로 둘지, 사용자 명시 `-e <abs>` 안내로 둘지 | 잠정: **degraded + 안내** | 사용자 확인 |
| ★D-H17 | `policy.audit.user` 기본 `uid` | 잠정 `uid` | 사용자 확인 |

---

## 10. 정본 반영 절(적용됨, v2.7)
§0.1(R12·R13) · §0.2(I11) · §1(원칙 2 부기) · §2(adapter 박스·계약) · §3(Host adapter 행·Worker session 키) · §4.2(`cause: takeover`) · §4.3(INV-2 부기·INV-4 부기·INV-7~9) · §5(레코드·`output_lines`·token 결속·다중 run status·binding 투영) · §6(명령표 `start`/`status`/`continue --take-over --run`/`abort --run`/`install --hosts --registration`/`hook`; 해소 표 INV-9 분류) · §7.1(binding 검증 캐시·배타성·다중 run·claim 투영) · §7.2(U4·`leader.observed` cadence·subagent 비보호) · §7.3(M 축·spool·stamp cache) · §7.4(`leader_ff` M≥2) · §8.1·§8.2(5열)·§8.3(채널·stdout 요약·R2 비보장) · §9(`source`·actor·귀속) · §12(지표·감사·가명화) · §13(adapter (i)·trust 비조작·reviewer hook off·deny `~/.pi`·등록 정규화 비교·take-over principal) · §14.1(행 추가·G24 개정) · §15(stale claim·conformance.json·min_version) · §16(팀 절·CI) · §16.1·§16.2 · §17(C-multi) · §18·§18.2(G19·G24 개정, G30–G33) · §19 · §20 · §21 · §27. packaging-install r1 §0.1·§4.1·§4.5·§4.8·§5.1·§5.7 최소 정정. AGENTS.md: INV-7~9 3줄 + "하지 않을 것" host 중립 1줄.

---

## 11. 회귀 원장 처분표(r1; r0 표에서 바뀐 행만 — 나머지 r0 그대로)

| 원장 | 처분 | 근거 |
|---|---|---|
| #295 | 유지 | 카드 표시만·run 허용 불변 — r1에서 `require_host_grade`·`hosts.allowed`를 삭제해 **어떤 등급도 `start`를 거부하지 않는다**(B 1-10의 "변경" 지적은 삭제로 해소) |
| #326 | **변경**(대응표와 일치, B 1-10) | gate = 제어기 verify만(모든 host); `run-command` bridge 인증은 G16(3단계) |
| #327 | 유지 | Codex runner receipt 유지; Claude·OMP는 `host_reported_success`/exit code 경로(`HostEvent` 입구 경유) |
| #328 | 유지 | 불일치 기록은 `host: unknown` + 진단(generic 행에 섞지 않음) |
| #100·#103 | 유지(비고: managed 항목 정규화 비교 — 치환·추가·삭제·placement는 그대로 위반, 동료의 비관리 키 변경은 진단) | U2 (5) |
| #42·#270 | 유지 | 로컬 등록(local_only 파일 또는 `info/exclude`), tracked `.gitignore` 미수정, exclude 관리 항목 교체 |
| #203 | 유지(비고: exit 0은 PreToolUse 판정기; PostToolUse bind 실패는 exit 2 — v1 원문) | B(R13 A20) |
| #65·#86 | 유지 | 단일 세션 이동 미지원(D-M15); take-over는 unbound 호출자만 |
| 신규 GM2 | 원장 없음 | checkout당 binding 배타성·take-over(U1) |
| 신규 GM3 | 원장 없음 | 동료 간 공유 등록 파일 false block(U2) |

---

## 12. 미검증·`[추정]`(r1)
- Claude: worktree 세션에서 main checkout `.claude/settings.local.json`의 **hook**이 로딩되는지(1a probe — boundary-hooks PR 전 `claude -p` 1회 + hook 관측); PreCompact `additionalContext`; `-p` PreCompact 실행; turn uuid.
- Codex: `codex exec`에서 trust 있는 hook 실행 여부·`hooks_config_folder_override`의 worktree 동작·현 셸 tool 이름·`-c features.hooks=false`·PostToolUse `tool_response` 모양 — 1b smoke.
- OMP: `info/exclude`된 `.omp/extensions/*.ts`가 native discovery(`gitignore: true`)에서 빠지는지(U2 (3)·D-H16); usage 이벤트; `--no-extensions`가 `.claude`/`.codex` MCP 상속을 끄는지.
- Pi: usage 응답별 합산 규칙; headless 로딩 경로 3종.
- 팀: portable 등록의 realpath 안정성; `kit.pin: exact` 운용 비용.
- 비용·n: L-H 4 host × 21 시나리오 × n=3 ≈ 250 run `[추정]` run당 $0.5–2 → $125–500/라운드.

---

## 13. 리뷰 지적 처분표

A = `multi-host-r0-gpt6-astra.md`, B = `multi-host-r0-fable51.md`. 검증은 원문 줄·외부 문서(§0.1 `[문서]`).

| 리뷰 | # | sev | 대상 | 처분 | 검증·근거 한 줄 |
|---|---|---|---|---|---|
| A | 1 | high | usage가 예산 blocked로 샘 | **수용** | 정본 §6에 `budget`·`budget_unknown` 발화 조건 없음 확인. §2.4 정의(spawn 호출만), Pi 응답별 합산, C13 3행 |
| A | 2 | high | "같은 Decision"이 C03·C04로 반증 | **수용** | 보장 3분리(K1), R12 문안 재작성, C03·C04 full/degraded 행 분리, 투영 기대값 등급별 |
| A | 3 | high | `--bare` + skill 의존 | **수용** | headless 문서: bare는 skill·CLAUDE.md 생략·OAuth 미사용 확인. D-H12 bare 부트스트랩(명시 render·키), C19, degraded R2 비보장 |
| A | 4 | high | HostEvent에 receipt·identity 없음 | **수용** | `test_host_continue_receipt.py:444-470`·`bind-host-worktree.py:35` 확인. `tool_use_id`·`host_reported_success`·`output_lines` 추가, 승격 금지 |
| A | 5 | high | 규칙 7 바이트 동치 불성립 | **수용** | `:1045`·`:106` 원문 확인. 부분 레코드 동치 + host별 기대값 |
| A | 6 | high | 투영 digest·L-H oracle 미명세 | **수용** | §5 seq 참조 확인. Decision 열 + 재부여 fact 열, 음성 대조군, 허용 경로 집합·n≥3 |
| A | 7 | high | 등급 산출 불가·팀 강제 부적합 | **수용** | §3.4 required/optional 정의와 예시 불일치 확인. 등급 재정의, D-H14 기각 |
| A | 8 | high | 기계 로컬 선언이 tracked 파일 문제 미해결 | **수용(U2)** | permissions 문서 local.json 규칙 확인. host 중립 로컬 등록 원칙 + managed 정규화 비교 |
| A | 9 | medium | exclude 패턴에 spec.md 없음·기존 exclude 교체 | **수용** | 정본 §9 D-R14(int ws spec.md 커밋) 확인. 5패턴 + 관리 항목 교체 guard |
| A | 10 | high | take-over가 R13과 다름 | **수용(U1)** | D-R5 확인. 단일 attempt 회전, commit 지점 = ledger, generic 포함, 옛 세션 한계 명시 |
| A | 11 | high | clone당 run 1개 vs R13 1a 다중 run | **수용** | D-R5 고아 run으로 1a에 M≥2 존재 확인 → R13 소유, r0 §5.4 철회 |
| A | 12 | medium | `min_version`은 동등 계약 pin 아님 | **수용** | `pin: exact\|compatible`, envelope 상한, profile digest·최종 policy·override 출처 기록 |
| A | 13 | high | Codex reviewer 격리를 1b 검증에 의존 | **부분 수용** | 1a 종료 조건은 fixture reviewer(정본 §20)라 불변; Codex 격리 실측을 실 provider smoke 선행 조건으로, 미충족은 unavailable 표시 |
| A | 14 | medium | Codex 소스 요약 오류 | **수용** | `lib.rs` 재확인(§0.1). PreCompact 주입 `[추정]` 하향, C21 |
| A | 15 | high | 무발화 hook은 `unrecognized_payload`를 못 남김 | **수용** | #195 원문 확인. K8 (d) 침묵 탐지 + C20 + OMP exclude/discovery 실측 |
| A | 16 | medium | allowlist ≠ 격리 | **수용** | D-H13 승격 조건 확장, OMP `-e` 금지 |
| A | 17 | medium | 익명화와 저장 필드 불일치 | **수용** | 기본 가명화·경로 digest·구조 allowlist·export 기본 redaction |
| A | 18 | medium | 1a 순서·#326 처분 | **수용** | 1a 재배치 §6.1(D-R21 기준), `feat/1-host-adapter`는 경계·정규화·fixture만, #326 변경 |
| B | 1-1 | high | K1이 "같은 결과"를 못 덮음 | **수용** | = A#2 |
| B | 1-2 | high | 투영 digest 계산 불가 | **수용** | = A#6 |
| B | 1-3 | high | `attempt_held` INV-1 비계산·R13 충돌 | **수용(U1)** | `attempt_held` 삭제, hook 층 binding 교체 + 제어기 attempt 회전 |
| B | 1-4 | high | tracked settings.json merge → dirty 또는 전원 integrity | **수용(U2)** | 로컬 등록 원칙(Claude local.json은 예시), managed 정규화 비교 |
| B | 1-5 | high | conformance.json 상시 stale·`full`이 hook 실행 비보장 | **수용** | 등급 키 변경·`registered/observed/measured`·거부 입력 아님 |
| B | 1-6 | high | PostToolUseFailure 미등록 | **수용** | hooks 문서 "After a tool call succeeds" 확인. 두 이벤트 등록, `exit_source: failure_error`, packaging §4.5 정정 |
| B | 1-7 | medium | 규칙 7 불만족 | **수용** | = A#5 |
| B | 1-8 | medium-high | delta 불완전(binding·bound 검사·guidance·R2) | **수용** | §2.3 표 보강, r0 "호출이 binding 기록" 철회, stdout 요약 채널 |
| B | 1-9 | medium-high | usage 결측 → budget | **수용** | = A#1 |
| B | 1-10 | medium | #295·#326 처분 | **수용(#326 변경) / #295는 삭제로 유지** | D-H14 기각으로 admission 변경 없음 |
| B | 1-11 | medium | Codex worker/CI hook 구조상 미실행 | **수용** | §0.1·§3.5 degraded by construction, 우회 플래그 금지 유지 |
| B | 1-12 | medium | 새 host "코어 변경 0" 불성립 | **수용** | 코어 host 필드 문자열+검증표, §3.6 체크리스트 |
| B | 1-13 | medium | L-H oracle·n=1 | **수용** | 허용 경로 집합·n≥3·inconclusive |
| B | 1-14 | medium | 침묵 탐지 | **수용** | = A#15 (ledger 교차 검증 카드) |
| B | 1-15 | medium | composition digest = 상한 | **수용** | `{id, version}`만, custom만 blob digest |
| B | 1-16 | medium | 감사 개인정보 | **수용** | = A#17 |
| B | 1-17 | low-medium | 규칙 4 `generic` 귀속 | **수용** | `host: unknown` + `attribution: mismatch` |
| B | 1-18 | low-medium | `--ci` + `--bare` 모순 | **수용** | `--ci` = `--hosts none`, budget reviewer만 |
| B | 1-19 | medium | reviewer pool host 의존 | **수용** | R12 문안·배너·`doctor` 가용 수 |
| B | 1-20 | medium | 1a 과대 | **수용** | §6.1 재배치; take-over는 R13 PR 소유 |
| B | 1-21 | low | 외부 사실 7건 | **수용** | §0.1 정정 (a)–(g) |
| B | 1-22 | low | 공격면 3건 | **수용** | §8 보강; (a)는 D-H14 기각으로 소멸 |
| B | D-H14 | — | 수정 후 채택 제안 | **기각 대신 삭제** | `unsupported`도 env 힌트·probe 기반이라 세션 거부 입력으로 두지 않음(역할 제외만) |
