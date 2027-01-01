# multi-host 제안 r0 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/multi-host.md` r0. 처분은 r1 끝 처분표.

# R12 제안(`docs/design/proposals/multi-host.md` r0) 적대적 리뷰 — Fable 5.1

대상: `docs/design/proposals/multi-host.md` @ `438ddee`. 근거: 정본 v2.6(`docs/design/agent-flow-v2-design.md`), `packaging-install.md` r1, `multi-work.md` r0, `midrun-conversation.md` r1, `docs/regression-ledger/v2-mapping.md`, `AGENTS.md`, `references/v1@b421c977/`(읽기 전용), 외부 문서·소스(아래 "확인한 외부 사실"). 저장소 파일은 수정하지 않았다. `[추정]` = 문서·코드로 도출했으나 실행으로 확인하지 않음.

## 0. 확인한 외부 사실(제안서 §0.1 대조)

| host | 제안서 주장 | 확인 결과 | 출처 |
|---|---|---|---|
| Claude | PostToolUse `tool_response`에 exit code 없음(Bash = `stdout·stderr·interrupted·isImage`), 실패는 `PostToolUseFailure.error` 첫 줄 `Exit code N` | **일치.** 추가로 PostToolUse는 "After a tool call succeeds"에만 발화, PostToolUseFailure 입력에 `is_interrupt`; 문서가 "`Exit code N` 첫 줄에 키를 걸고 나머지는 표시 텍스트로 취급하라"고 명시 | https://code.claude.com/docs/en/hooks (PostToolUse·PostToolUseFailure 절) |
| Claude | 같은 이벤트 hook 병렬, command timeout 600s(UserPromptSubmit 30s, SessionEnd 1.5s) | **일치**("its matching hooks run in parallel") | 같은 문서 |
| Claude | `-p`는 trust 대화 없이 저장소 `.claude/settings.json` hook 실행, `--bare`는 hook·skill·CLAUDE.md·MCP 건너뜀, 향후 `-p` 기본 | **일치**("Without `--bare`, a `-p` session runs the hooks in a project's `.claude/settings.json` … even in a folder you've never trusted"; "`--bare` … will become the default for `-p` in a future release"). 추가: **대화형 세션은 trust 수락 전까지 `~/.claude/settings.json`을 포함한 모든 settings 파일의 hook을 보류**한다("holds back hooks from every settings file … until you accept the workspace trust dialog") → 제안서 §4.5 doctor의 "trust 상태: Claude 해당 없음"은 틀림 | https://code.claude.com/docs/en/headless , hooks 문서 "Workspace trust" 절, https://code.claude.com/docs/en/permissions "What runs before you trust a folder" |
| Claude | `--session-id`·`--safe-mode`·`--no-session-persistence`·`--max-budget-usd`·JSON `total_cost_usd`·`session_id` | **일치.** `--safe-mode`는 hook·MCP·CLAUDE.md·skill 전부 비로딩. 추가로 `--settings '{"disableAllHooks": true}'`가 문서화된 hook 비활성 수단, `.claude/settings.local.json`은 "gitignored when Claude Code saves a setting to it", tracked이거나 `.claude`가 symlink면 "repository-supplied"로 취급 | https://code.claude.com/docs/en/cli-reference , permissions 문서 "When your local settings file needs trust" |
| Claude | 공통 입력 `agent_id`·`agent_type`; `tool_use_id` | **일치**(`agent_id`·`agent_type`은 공통 필드, `tool_use_id`는 이벤트별) | hooks 문서 |
| Codex | `HOOK_EVENT_NAMES_WITH_MATCHERS: [&str; 9]`가 `PreToolUse·PermissionRequest·PostToolUse·PostModelRequest`로 시작; Stop·compact·session 계열 이름 `[추정]`; `UserPromptSubmit` 상당 미확인 | **부분 불일치**(main @ `5c6ef3d`): `HOOK_EVENT_NAMES`(14) = PreModelRequest·PostModelRequest·PreToolUse·PermissionRequest·PostToolUse·PreCompact·PostCompact·SessionStart·SessionEnd·**UserPromptSubmit**·SubagentStart·SubagentStop·Stop·Interrupt; matcher 9종 = PreToolUse·PermissionRequest·PostToolUse·PreCompact·PostCompact·SessionStart·SessionEnd·SubagentStart·SubagentStop(**PostModelRequest 아님**). 즉 Codex에 `UserPromptSubmit`·`SessionStart`·`PreCompact`·`Stop`이 있다 | `codex-rs/hooks/src/lib.rs` |
| Codex | PostToolUse required = `tool_name·tool_response(true)·tool_use_id`(+`hook_event_name·cwd·model`) | **불완전**: required 11개 = `cwd·hook_event_name·model·permission_mode(enum default\|acceptEdits\|plan\|dontAsk\|bypassPermissions)·session_id·tool_input·tool_name·tool_response(true)·tool_use_id·transcript_path·turn_id`. `exit_code` 정의 없음(일치). **`session_id`가 payload에 있다**(제안서는 `CODEX_THREAD_ID` env·`thread.started`만) | `codex-rs/hooks/schema/generated/post-tool-use.command.input.schema.json` |
| Codex | hook trust 영속(TUI `startup_hooks_review`), 우회 `--dangerously-bypass-hook-trust`, `allow_managed_hooks_only` | **일치.** `startup_hooks_review.rs` 존재("Hooks need review / N hooks are new or changed"), `bypass_hook_trust` 플래그("DANGEROUS. Intended only for automation"), discovery.rs: 비관리 hook은 **해시 일치 시에만 trusted**, 아니면 `Untrusted`/`Modified`로 "listed but not executed"; `allow_managed_hooks_only`면 plugin hook 전부 skip. `exec` JSONL 처리기에 `HookStarted/HookCompleted` 통지 처리 코드가 있어 exec 경로에서 hook이 돌 수 있음(trust 전제) | `codex-rs/hooks/src/engine/discovery.rs`, `codex-rs/tui/src/startup_hooks_review.rs`, `codex-rs/utils/cli/src/shared_options.rs`, `codex-rs/exec/src/event_processor_with_jsonl_output.rs` |
| Codex | `--ignore-user-config`로 프로젝트 hook 비활성 `[추정]` | 플래그 정의는 "Do not load `$CODEX_HOME/config.toml`"뿐 → 프로젝트 `.codex/hooks.json`은 계속 로딩될 가능성(`[추정]`). discovery.rs는 project layer의 `hooks.json`을 `dot_codex_folder/hooks.json`에서 읽고, **worktree용 `hooks_config_folder_override`**("point hook discovery at the matching folder from the root checkout while the rest of the project config still comes from the worktree")가 있다 | `codex-rs/exec/src/cli.rs`, `codex-rs/config/src/state.rs` |
| Codex | `exec --json` 이벤트·`command_execution{exit_code?, status}`·`turn.completed.usage` | **일치**(`exit_code: Option<i32>`, status `in_progress\|completed\|failed\|declined`, usage 5필드, `thread.started{thread_id}`) | `codex-rs/exec/src/exec_events.rs` |
| OMP | `omp`, pi fork, `.omp/extensions` cwd만, `tool_call` 오류·timeout fail-closed 30,000ms `extensionHandlers.toolCallTimeoutMs`, `isProjectTrusted()` 항상 true, `--trusted-extension` 정확 allowlist, `--mode json`, `--max-cost` rc 3 | **일치.** 추가: `--trusted-extension`은 "absolute, existing files; symlinks are resolved", **`-e/--extension`·`--hook`과 병용 불가**, "in-process module allowlist, not a sandbox"; `--no-extensions`는 explicit `-e` 경로는 계속 로딩; legacy hook 러너는 `tool_call` timeout 없음; README가 `.claude·.cursor·.codex…`의 rules·skills·MCP를 상속(hook은 미언급) | `can1357/oh-my-pi` README, `docs/extensions.md`, `docs/extension-loading.md`, `docs/hooks.md`, `docs/cli-reference.md` |
| Pi | trust 게이트 자원·결정 순서·print/json/rpc에서 보호 자원 skip | **일치**, 단 **`defaultProjectTrust: "always"`면 headless에서도 보호 자원 로딩**(제안서 §12 "다른 경로 없을 가능성 높음"은 틀림). `tool_call` handler 실패는 차단(fail-safe), 확장은 print/json/rpc 모드에서도 로딩, `message_update.usage{input,output,cacheRead,cacheWrite,totalTokens,cost{…}}`·`tool_execution_end{toolCallId,result,isError,durationMs}` 확인, exit code 개념 없음 | `badlogic/pi-mono` `docs/security.md`·`extensions.md`·`json.md` |

---

## 1. 결함 목록

### 1-1. K1 "정확성은 host에 없다"가 R12 문안의 "같은 결과"를 덮지 못한다
- **severity: high**
- **위치**: §0 K1, §1.1 R12 문안("같은 완료 판정·같은 경계 판정·같은 ledger 기록"), §2.3, §4.1 L-D (c)·(d), §4.2 C03·C04·C18
- **주장**: K1이 참인 것은 INV-2(같은 `(ledger, policy)` → 같은 Decision)뿐이다. 그런데 host는 **ledger 자체**를 바꾼다. C03이 스스로 적듯 full은 "fact 0건 → `continue` 정상", degraded는 "쓰기 발생 → `blocked(leader_status_drift)` + 승인 대기"다. 같은 시나리오에서 Decision 열(列)이 `advance` vs `blocked`로 갈리고, C04는 `rm`이면 복구 불가다. 그러면 §1.1 R12의 "같은 경계 판정·같은 ledger 기록"은 거짓이고, §4.1 (c) "네 ledger의 투영 digest가 같아야 한다 — 다르면 host가 Decision에 샜다"와 (d) "blocked 사유 집합 동일"은 C03·C04·C18(generic == Claude full)과 **같은 문서 안에서 모순**이다. 사용자 요구 원문은 "같은 결과"이고 제안서는 이를 "Decision 함수 불변"으로 조용히 재정의했다.
- **근거**: multi-host.md:14(K1)·:51(R12)·:224(투영 digest 정의)·:231-232(C03·C04 degraded 열)·:246(C18 "투영 digest == Claude full"); 정본 §4.3 INV-2(:170)·§7.2 status 축(:257).
- **대안**: R12 문안을 "Decision 함수와 gate 입력은 host 불변이며, host가 바꾸는 것은 **궤적**(사전 차단 유무 → 사후 blocked 발생·승인 횟수·복구 가능성)이고 그 차이는 `degraded_delta`로 열거·측정된다"로 고친다. L-D (c)는 "시나리오별 기대 Decision 열 + 허용 delta"로 바꾸고, C03·C04는 full/degraded 기대를 분리한 두 행으로 적는다. "run 허용 불변"이 체감 품질 저하를 가리지 않도록 §2.3 배너에 "degraded에서는 leader 파괴 명령이 사후에만 잡힌다 — 복구 불가 가능"을 1a 문구로 고정한다.

### 1-2. host-불변 ledger 투영 digest는 정의대로 계산할 수 없다
- **severity: high**
- **위치**: §4.1 "host-불변 ledger 투영", K6
- **주장**: 투영은 `evidence.command(source=hook)` 레코드 **전체**를 마스킹한다. 그러면 full 모드 ledger에는 generic에 없는 레코드가 끼어 이후 모든 `seq`가 밀리고, 마스킹 목록에 없는 `edge.taken.facts[seq]`·`node.entered.inputs{type: seq}`·`node.adopted.receipt_ref`·`approval.*.observation_seq`·`spec.observed` 참조·`attempt.reserved` 순서가 전부 달라진다. 또 `worker.turn_started`의 발화 시점이 "첫 spool 레코드"(full) vs "첫 `af` 호출"(degraded)로 달라 레코드 **순서**가 바뀐다. seq 재번호·순서 정규화 규칙이 없으므로 (c)는 기계적으로 "항상 다름"을 낸다.
- **근거**: multi-host.md:224; 정본 §5 레코드 타입(:186-187: `edge.taken {from_invocation, key, facts[seq], …}`, `node.entered {…, inputs{type: seq}}`), §8.1(:292 turn_started 정의), 제안서 §2.3 표 spool 행(:111 "첫 `af` 호출로 대체").
- **대안**: 투영을 "레코드 바이트"가 아니라 **Decision 열**(`continue`마다 `next()`가 낸 enum + blocked reason)과 **fact 타입 열**(마스킹 타입 제거 후 seq를 0부터 재부여, 참조 필드는 재부여 표로 치환)로 정의한다. 그래도 1-1의 C03·C04는 열이 다르므로 시나리오별 기대값이 필요하다.

### 1-3. D-H7 `blocked(attempt_held{host, session})`는 INV-1로 계산할 수 없고 R13 D-M2와 충돌한다
- **severity: high**
- **위치**: §0 K10, §5.3, §9 D-H7, §6 1a 표 "`continue --take-over`·`attempt.taken_over`·`blocked(attempt_held)`"
- **주장**: (a) `continue`가 "활성 attempt token이 **다른 세션**에 묶여 있다"를 판정하려면 호출 세션의 identity가 필요한데, 정본 D-R5는 "CLI는 호출 세션을 모르므로 세션 기준으로 거부하지 못한다(argv `--host-session-id` best-effort)"고 확정했다. 1단계 host 세션 attempt는 제어기가 띄우지 않아 `worker.started.session_id`도 hook(binding)이 줘야만 있고, generic에는 session id 자체가 없다(§2.3 "없으면 `null`"). 따라서 degraded/generic에서 `attempt_held`는 공허(두 터미널이 같은 attempt를 동시에 몬다)이고 Claude에서는 hook 출력 의존이다 — "blocked는 ledger만으로 계산"(INV-1)과 어긋난다. (b) R13은 같은 `--take-over` 플래그로 **binding 수준** takeover(`binding.takeover{from_session,to_session}`, hook이 receipt nonce 대조 후 binding 교체)를 정의한다. R12는 **attempt 수준** takeover(`attempt.taken_over`, token 폐기)를 정의한다. 같은 플래그·다른 fact·다른 키·다른 실행 주체(hook vs 제어기)다.
- **근거**: multi-host.md:313·:358·:418; 정본 §6 start 행(:202 "CLI는 호출 세션을 모르므로"), §4.3 INV-4 부기(:172 "kind=host attempt는 … token 폐기만으로 회전"), §6 blocked enum(:227 — `attempt_held` 없음); multi-work.md:14(K-M3)·:138(§3.2 takeover)·:325(D-M2).
- **대안**: takeover는 **하나**로 합친다: 사용자 동작 = `continue --take-over` 1회; hook 층이 binding을 교체(R13 K-M3)하고 제어기 층은 그 결과로 attempt를 회전(`attempt.taken_over`는 `binding.takeover`의 하위 필드 또는 같은 레코드)한다. `attempt_held`는 blocked 사유로 두지 않고(INV-1 비계산), "둘째 세션은 unbound"(R13 K-M3)가 유일한 차단이다. degraded에서는 binding이 없으므로 takeover 개념이 없음을 `degraded_delta`에 적는다.

### 1-4. 팀 1a의 핵심 결함: tracked `.claude/settings.json`에 기계 로컬 절대 경로를 merge하면 leader가 dirty가 되거나 동료 전원이 `hook_integrity`에 걸린다
- **severity: high**
- **위치**: §0 K9, §5.1 표 "host 등록 파일 … install이 `info/exclude`에 추가(**untracked일 때**)", §9 D-H4(1b), §7 A9
- **주장**: 회사 팀은 `.claude/settings.json`을 흔히 tracked로 둔다(권한 규칙 공유). 1a `install`이 managed 항목을 merge하면 (i) 커밋하지 않으면 leader 작업 트리가 영구 dirty → 정본 §7.1 "dirty leader는 `--allow-dirty` 명시 시에만"이라 **모든 `start`에 `--allow-dirty`**가 필요하고, (ii) 커밋하면 절대 경로가 저장소에 들어가 동료 전원이 `blocked(hook_integrity)`(R13 GM3)가 된다. 제안서 §5.1은 untracked 경우만 처리하고 tracked 경우는 1b D-H4·미정 D-M3으로 미룬다. "팀으로 안정적으로"가 요구인데 1a에 답이 없다. 한편 Claude 문서상 `.claude/settings.local.json`은 settings 파일이고(hook 로딩 대상 `[추정: hooks 문서가 "settings file" 전부를 대상으로 함]`) Claude가 쓰면 gitignore된다 — 1a에서 쓸 수 있는 기계 로컬 등록 위치가 이미 있다.
- **근거**: multi-host.md:291·:382·:415; 정본 §7.1(:244); multi-work.md:143(GM3)·:326(D-M3); permissions 문서 "`.claude/settings.local.json` … gitignored when Claude Code saves a setting to it", "When the file is tracked in git, or `.claude` is a symlink, Claude Code treats it as repository-supplied".
- **대안**: 1a 기본 등록 위치를 `.claude/settings.local.json`로 바꾸고(tracked이거나 `.claude`가 symlink면 install이 거부·안내, #4 "host root symlink면 건너뜀"과 같은 규칙), `.claude/settings.json`은 "사용자 명시 `--registration shared`"로만. D-H4(이식형)·D-M3을 한 결정으로 합쳐 1a에서 확정한다. hook integrity는 "등록 파일의 **managed 항목**"만 비교하고 동료가 바꾼 비관리 키는 진단으로 분리한다(#103 "기록과 다르면 위반"은 managed 항목에 대한 말).

### 1-5. `assets/conformance.json`의 버전 범위 등급은 설계상 늘 stale이다
- **severity: high**
- **위치**: §0 K7·K8, §4.4·§4.6, D-H3·D-H14, §5.2 `require_host_grade`
- **주장**: Claude Code는 같은 문서 페이지 안에서 v2.1.286·.295·.302를 인용할 만큼 주 단위로 릴리스되고 자동 업데이트된다. kit 릴리스가 측정한 `versions: ">=2.1.300,<2.2"` 같은 범위는 며칠 안에 벗어나 `grade: unknown(stale)`이 **정상 상태**가 된다. 그러면 (i) `status` 카드는 상시 "측정 안 됨" 소음, (ii) 팀 pin `require_host_grade: full`은 동료의 host가 자동 업데이트되는 순간 `start` rc 2 → 팀 전체가 kit 릴리스를 기다린다. 또 1a 행은 `measured: false`를 허용하므로 등급 라벨에 측정이 없다. 게다가 `run.created.host_compat.grade`는 **등록 파일**로 결정되므로 Claude `--bare`(hook 0)에서도 `full`로 기록된다 — §2.3이 "두 경우를 구분하지 못한다"고 인정한 그대로 `require_host_grade: full`은 hook이 실제로 도는지 보장하지 못한다.
- **근거**: multi-host.md:20-21·:264-269·:273·:303·:353; headless 문서(버전 표기들); §2.3(:102).
- **대안**: 등급 키를 "host 버전 범위"에서 떼고 **(fixture digest ↔ kit) × (install 시 probe 결과)**로만 산출한다. 버전은 "마지막 검증 버전"으로 표시만. `require_host_grade`는 `unsupported`(required capability 부재·L-D 실패)만 거부하고 `unknown`은 통과시킨다(또는 이름을 `refuse_unsupported_host: true`로). `full` 등급은 "hook이 이 세션에서 관측됨"을 전제로 하지 않으므로 라벨을 `registered`/`observed`로 바꾼다.

### 1-6. Claude adapter가 `PostToolUseFailure`를 등록하지 않아 실패한 명령(RED·실패 verify)이 spool·tripwire에서 사라진다
- **severity: high**
- **위치**: §3.2 `map_event`, §3.5 "이벤트 매핑(kit 9종)" Claude 열, §3.3 규칙 1, packaging §4.5 hook 표(PostToolUse만)
- **주장**: Claude PostToolUse는 "After a tool call succeeds"에만 발화하고 Bash exit≠0은 `PostToolUseFailure`다. §3.3은 `event: post_tool_failure`·`failure_hint: N`을 정의하지만 §3.5 매핑에는 PostToolUseFailure가 없다. 결과: (i) 모든 RED 실행(정의상 exit≠0)이 spool에 없어 §9 `red_candidate` 힌트가 Claude에서 생기지 않고 `max_red_probes`를 늘 소비, (ii) 실패한 명령이 leader에 쓴 변경은 다음 **성공** 명령의 tripwire까지 미탐, (iii) #326·#196 fixture("exit 7")가 Claude에서는 PostToolUse로 들어올 수 없어 L-D C05의 Claude 열이 공허. 또 규칙 1은 Claude 성공 이벤트를 `exit_code: null, exit_source: none`으로 두는데, v1 Claude guidance 경로는 `successful_tool_event`(`bind-host-worktree.py:38-52`)로 성공을 보조 판정했다. `HostEvent`에 그 필드가 없어 "성공 관측 없음"과 "알 수 없음"이 구분되지 않고, §11 "#327 유지 — Claude·OMP exit code 경로 유지"가 성립하지 않는다(Claude가 Codex처럼 receipt 없이 fail-closed가 되거나, 미지에 fail-open이 된다).
- **근거**: hooks 문서(PostToolUse "After a tool call succeeds"; PostToolUseFailure `error: "Exit code 1\n…"`); multi-host.md:146·:154·:187·:443; packaging-install.md:245-249; `references/v1@b421c977/hooks/bind-host-worktree.py:38-52`; `tests/test_host_protection_matrix.py:259-277`.
- **대안**: Claude adapter는 spool·tripwire·bind를 `PostToolUse`와 `PostToolUseFailure` 둘 다에 등록(matcher는 같은 tool 이름 alternation, `is_interrupt`로 분기). `HostEvent`에 `host_reported_success: true|false|null`을 추가하고 규칙 1을 "정수 exit code는 payload 키에서만; `Exit code N` 파싱은 `exit_code: N, exit_source: failure_error`로 기록(없는 것과 0은 다르다는 원칙은 유지 — 파싱된 N은 '없음'이 아니다)"로 정정한다.

### 1-7. HostEvent 규칙 7(정규화 동치)은 그대로는 만족 불가능하다
- **severity: medium**
- **위치**: §3.3 규칙 7, guard `test_host_payload_fixtures_normalize_to_the_same_fact`
- **주장**: 제외 목록(`host·host_version·tool.name_raw·session_id·raw_digest·exit_source`) 밖의 필드 중 host마다 필연적으로 다른 것이 있다: `exit_code`(Claude `null` vs OMP `7` vs Codex `[추정]`), `event`(같은 실패 명령이 Claude는 `post_tool_failure`, OMP는 `post_tool`), `permission_mode`(Claude·Codex만), `agent_id`, `cwd`(fixture 자리표시자). C05 같은 시나리오에서 "나머지 바이트 동일"은 실패한다.
- **근거**: multi-host.md:160; §0 확인 표(Claude PostToolUseFailure, Codex schema `permission_mode`, OMP `details.exitCode`).
- **대안**: 동치를 **부분 레코드**로 정의한다 — `(event_class ∈ {pre_tool, post_tool_or_failure}, tool.class, command, paths, decision)`. 나머지는 host 열로 기록하고 fixture 기대값을 host별로 둔다.

### 1-8. degraded mode의 `degraded_delta`가 불완전하다 — binding·bound 검사·recorder·R2가 빠졌다
- **severity: medium-high**
- **위치**: §2.3 표(binding·render 행), K2
- **주장**: (a) "binding(세션↔checkout): `af continue`·`status` 호출 자체가 기록"은 정본·R13과 충돌한다 — 정본 §5 "binding은 여기서만 생긴다"(hook이 `next_command:` 줄을 파싱), R13 K-M4 "새 binding 생성 경로는 lifecycle 출력뿐", 정본 G7 "`status`는 쓰기 0". CLI가 binding을 쓰면 세 계약을 깬다. (b) binding이 없으면 "bound 세션 자기 run만"(recorder `spec confirm`·`plan submit`·own-abort #371)의 bound 판정이 **cwd 기준으로 강등**되는데 delta에 없다. `guidance_eligible`(명시 `continue` 뒤에만, #327·#328)도 저장 주체가 없다. (c) render 재주입 0 → 압축 뒤 에이전트는 entry skill을 잃고 `wait(spec_delta_pending)`·`pause`에서 영원히 멈출 수 있다. R2("압축·세션 교체돼도 끝까지 수행")는 명시 요구인데 degraded가 R2를 보장하지 않는다는 선언이 없다. "R2 지표로 측정"은 보장이 아니다.
- **근거**: multi-host.md:111-113; 정본 §5(:188 "binding은 여기서만 생긴다")·§6 status 행(:203)·§0.1 R2(:14); multi-work.md:15(K-M4)·:95.
- **대안**: delta 표에 행 추가 — "binding 없음 → bound 검사는 int ws cwd + `_foreign_checkout_target`만, guidance_eligible 없음(guidance는 `continue` stdout에 항상 포함), own-abort 특권은 cwd 기준". R12 문안에 "degraded는 R2를 보장하지 않는다"를 명시하고, host 불변 재주입 채널로 **`continue`·`status` stdout 머리에 render 요약(상한 크기)을 항상 출력**한다(stdout은 모든 host의 모델이 읽는다).

### 1-9. usage 결측이 `blocked(budget|budget_unknown)`로 새는 경로가 정의되지 않았다
- **severity: medium-high**
- **위치**: §2.2 표 usage 행, §2.3 usage 행("`af cost`의 null 비율"), K2
- **주장**: 정본은 `budget`·`budget_unknown`을 blocked 사유로 두지만 발화 조건을 적지 않는다. 1단계 worker는 host 세션이라 `cost.call(kind=host, usd=null)`이 매 attempt 생긴다. `--budget`이 설정된 run에서 (i) `null`을 "알 수 없음 → `budget_unknown`"으로 취급하면 degraded/host 세션 run은 첫 `continue`에서 전부 blocked — host 차이가 Decision에 샌다; (ii) 무시하면 CI 예제의 `--budget`은 worker에 대해 공허하고 reviewer 호출만 센다. 어느 쪽이든 K1이 "존재하면 결함"이라 한 경로다.
- **근거**: 정본 §6 blocked enum(:227)·재평가형 표(:232 `budget_unknown`)·§16(:549 CI 예제 `--budget`)·§16.2(:560); multi-host.md:96·:116.
- **대안**: `budget`은 "제어기가 spawn한 호출의 확정 usd 합"으로만 판정, `budget_unknown`은 "spawn 호출의 usage가 결측"일 때만(kind=host 결측은 제외). `status` 카드에 "host 세션 비용 미관측 — budget 미적용"을 표시. 정본 §6에 정의 추가.

### 1-10. #295·#326 처분이 대응표·원문과 어긋난다
- **severity: medium**
- **위치**: §11 처분표(#295 유지, #326 유지)
- **주장**: (a) #295 원문은 "host 연결 카드는 표시만 하고 **run 허용을 바꾸지 않는다**"다. `policy.require_host_grade`·`hosts.allowed`는 host 연결 상태로 `start`를 rc 2로 거부한다 — "blocked가 아니라 시작 거부"라는 구분은 원문에 없다. AGENTS.md 규칙상 `#295 — 변경(팀 pin 명시 시 start 거부)`로 적어야 한다. (b) 대응표는 #326을 이미 `변경`(⚠ gate는 제어기 verify만)으로 처분했는데 제안서는 `유지`로 적었다.
- **근거**: ledger.md L251(#295), v2-mapping.md:143(#326 변경); multi-host.md:441·:444·:119·:304.
- **대안**: #295 변경 명시 + 거부 조건을 "팀 pin이 **명시**했을 때만, 기본값은 표시만"으로 좁히고 guard `test_host_grade_never_changes_run_admission_without_team_pin`; #326은 `변경`으로 맞춘다.

### 1-11. Codex spawn worker(3단계)·CI에서 kit hook은 구조적으로 돌지 않는다 — 제안서가 금지한 플래그가 유일한 수단이다
- **severity: medium**
- **위치**: §0.1 Codex 행("hook 실행은 core라 exec에서도 돈다 `[추정]`"), §3.5 "sandbox 끄는 옵션(launcher 금지)"에 `--dangerously-bypass-hook-trust`, §3.2 spawn Codex argv, §4.3 L-H Codex 전제
- **주장**: Codex의 비관리 hook은 **해시가 trust 기록과 일치할 때만** 실행되고(discovery.rs `HookTrustStatus::Untrusted` → "listed but not executed"), 리뷰 UI는 TUI(`startup_hooks_review.rs`)뿐이다. kit install/upgrade는 hook 명령 문자열·digest를 바꾸므로 매번 `Modified`가 되고, `codex exec`에는 리뷰 UI가 없다. 따라서 (i) 3단계 Codex worker·CI는 `--dangerously-bypass-hook-trust`("DANGEROUS")를 상수 argv에 넣지 않는 한 **항상 degraded**이고, 제안서는 그 플래그를 launcher 금지 목록에 두었다(옳다); (ii) 1b Codex **세션** host도 kit 업그레이드마다 사용자가 TUI에서 재승인해야 한다. "exec에서도 돈다"는 trust가 있을 때의 이야기다.
- **근거**: 위 §0 확인 표 Codex 행; multi-host.md:36·:138·:195·:251.
- **대안**: §3.5 Codex 행에 "worker/CI 역할 = degraded by construction(hook trust 리뷰 UI 없음)"을 적고 `conformance.json` Codex `worker` 행을 `degraded`로 선언. `doctor`는 "kit 업그레이드 뒤 Codex `/hooks` 재승인 필요"를 세대 번호와 함께 안내. 관리자 배포는 `requirements.toml` managed hook 경로(`Managed` 상태는 trust 불요)를 2단계 옵션으로 검토.

### 1-12. 새 host 추가 절차가 "코어 변경 0"으로 닫히지 않는다
- **severity: medium**
- **위치**: K3, §3.6
- **주장**: (a) `Host` enum이 `af-host`에 있어도 `actor.host`·`host_compat`·`run.created`·`worker.started.launch`·`evidence.command.source`는 `af-core`의 레코드 스키마이고 정본 §12는 "이벤트의 `reason`·`kind`는 고정 enum만"이라 host 이름 enum이 코어 스키마에 있어야 한다 → 새 host = 코어 스키마 변경 + ledger `schema` 호환성 검토. (b) §3.5 "1단계 역할" 열과 reviewer pool(#30 v1 규칙)·deny 목록(#197 `~/.pi` 추가)·`JSON_REGISTRATION_FILES`·`_HOST_HINT_ENV`·entry skill 본문(generic 절)·midrun D-R19("Codex 미등록")가 전부 host별 상수이고 adapter 밖에 흩어져 있다. 제안서 §3.6 7단계에 이들이 없다.
- **근거**: multi-host.md:16·:199-207; 정본 §12(:493)·§13(:501); multi-work.md:94.
- **대안**: 코어 레코드의 host 필드를 **문자열 + 검증 테이블(adapter crate가 제공)**로 두어 `af-core`가 `Host` 타입을 import하지 않게 하고, §3.6에 "host별 상수 목록(등록 파일 집합·deny 목록·env 힌트·entry 문구·reviewer 자격)" 체크리스트를 추가한다.

### 1-13. L-H "fact 경로 == oracle"·n=1은 host 결함과 모델 분산을 구분하지 못한다
- **severity: medium**
- **위치**: §4.1 L-H 판정, §4.3 실패 분류, §12 비용(n=1)
- **주장**: 재시도·review round·`continue` 횟수는 모델에 따라 달라 "타입·순서" 경로는 host 불변이 아니다. n=1에서 `degraded_delta` 밖 차이를 "결함 티켓"으로 분류하면 오탐이 결함 큐를 채운다. midrun C-mid는 같은 이유로 "허용 결과 집합 + behavioral oracle"로 바꿨다(J M9).
- **근거**: multi-host.md:222·:252·:492; midrun-conversation.md:23(K10).
- **대안**: oracle을 허용 경로 집합(타입 정규식·불변 조건: `done` 전제 충족, blocked 사유 ⊆ 허용 집합, `authorized_by.kind` 분포)으로 정의하고 결함 분류는 n≥3 재현 뒤, 1회는 `inconclusive`.

### 1-14. host 회귀 감지 (c) `unrecognized_payload`는 "침묵"을 보지 못한다
- **severity: medium**
- **위치**: §4.6 2·3, K8
- **주장**: #195의 사고는 tool 이름이 바뀌어 matcher가 **아예 발화하지 않은** 것이다. 발화하지 않은 hook은 `unrecognized_payload`를 남길 수 없다. 따라서 (c)는 "모양이 바뀐 채 발화한" 경우만 잡고, 가장 위험한 회귀(무발화)는 (a) canary(주 1회 수동)까지 숨는다.
- **근거**: ledger.md L107(#195 "강제 hook이 침묵"); multi-host.md:277-278.
- **대안**: ledger 측 교차 검증 — `continue`는 ledger가 아는 사건(세션이 `af continue`를 불렀다)이므로, bound 세션에서 `continue`가 n회 기록됐는데 spool에 그 호출의 `evidence.command`가 0건이면 `status` 카드에 "hook silent(n)"를 표시(차단 0). 이것은 관측이지 gate가 아니라 #181과 양립한다.

### 1-15. 팀 pin의 composition digest는 kit 버전 상한으로 작동한다
- **severity: medium**
- **위치**: §5.2 pin 파일(`composition: {id, version, digest}` "다르면 start 거부"), D-H6("상한 없음")
- **주장**: 내장 `core-stage1@1`의 원문 바이트가 kit 릴리스에서 바뀌면(주석·정책 기본값 수정) 더 새 kit을 쓰는 동료는 digest 불일치로 `start` 거부 → 사실상 정확한 kit 버전 고정. D-H6 "상한 없음"과 모순. pre-release 순서(`2.0.0-alpha.<n>`)도 미정(제안서 §12가 자인).
- **근거**: multi-host.md:302·:417·:491; 정본 §10.4(:403 digest = 원문 바이트).
- **대안**: 팀 pin은 `composition: {id, version}`만 고정하고 digest는 kit 자신의 registry와 대조(이미 §10.4). custom composition만 blob digest. 버전 비교는 semver 2.0 pre-release 규칙으로 명시.

### 1-16. 감사 필드가 개인정보를 영구·반출 아티팩트에 넣는다
- **severity: medium**
- **위치**: §5.6, D-H10, K11
- **주장**: `actor.user{uid, login}`·`run.created.git_identity_observed`(email)·`authorized_by.source.ref`(Claude `transcript_path` = `~/.claude/projects/…` 사용자 홈 경로)가 ledger → archive(90일 기본, 재clone 보존) → `af export`(팀·CI 아티팩트)로 흐른다. email·login은 식별 정보이고 I9(보존·삭제 정책)와 충돌한다. `policy.audit.user`가 있어도 `git_identity_observed`는 옵션 밖이고 transcript 경로는 redaction 대상이 아니다.
- **근거**: multi-host.md:331-332; 정본 §0.2 I9(:36)·§5 보존(:194)·§12 redaction(:493).
- **대안**: 기본 `policy.audit.user: uid`, `login`·email은 opt-in, `git_identity_observed`는 `policy.audit.user: email`일 때만, `source.ref`는 경로 대신 `sha256(path)` + host 세션 id. `af export --redact-identity` 기본 on.

### 1-17. 규칙 4의 "불일치 → `generic`"은 #328과 다르다
- **severity: low-medium**
- **위치**: §3.3 규칙 4
- **주장**: #328은 host 표기가 없거나 다른 기록을 "어느 host 행의 실행 관측으로도 세지 않고 전체 진단에만" 남긴다. `generic`으로 기록하면 generic 행에 "실행 관측 있음"이 생겨 Codex 아래 등록된 Claude hook이 generic 관측으로 둔갑한다.
- **근거**: ledger.md L317(#328); multi-host.md:157.
- **대안**: `host: unknown`(generic과 구분되는 값) + `attribution: mismatch{declared, registered}` 진단 필드.

### 1-18. `--ci` 설치가 `--hosts claude`를 등록하면서 `--bare`를 권장한다
- **severity: low-medium**
- **위치**: D-H2("CI `--bare` 경로가 곧 이것"), D-H12, packaging §5.7 예제(`install --ci --hosts claude`)
- **주장**: CI에서 `--bare`면 등록된 Claude hook은 절대 돌지 않는데 등록은 남고 `hook_integrity`는 그 등록 파일을 계속 검증한다. 무해하지만 "degraded = generic"이라는 D-H2 등식이 설치 형상과 어긋나고, `host_compat.grade`는 `full`(등록 기준)로 기록된다(1-5).
- **근거**: multi-host.md:413·:423; packaging-install.md:323·:327.
- **대안**: `--ci`는 `--hosts none`을 기본으로 하고 `grade: degraded(ci)`를 기록; 1단계 worker가 host 세션이므로 CI의 `--budget`은 reviewer에만 적용됨을 §16에 명시(1-9).

### 1-19. reviewer pool이 host 환경에 의존해 `done` 도달 자체가 host별로 다르다
- **severity: medium**
- **위치**: §4.2 C09, §3.7, A11
- **주장**: OMP·Pi만 설치된 동료는 `review_unavailable`로 영원히 `done`에 닿지 못한다. 이것은 #30 계약의 귀결이고 측정 뒤 재판정이 맞지만, "OMP·Pi에서도 안정적으로 동작"이라는 요구에 대해 R12 문안·`doctor`가 "Claude 또는 Codex CLI가 `done`의 **필수 전제**"임을 말하지 않는다. 사용자가 체감하는 "host별 결과 차이"의 가장 큰 항목이 degraded_delta 밖에 있다.
- **근거**: multi-host.md:237·:211·:384; 정본 §9(:320)·§4.1(:157).
- **대안**: R12 문안에 "완료에는 reviewer 자격 host(1단계 Claude·Codex) CLI가 필요하다 — session host와 reviewer host는 별개"를 넣고 `doctor`·`start` 배너가 reviewer 가용 수를 표시.

### 1-20. 1a 범위가 수직 경로를 되돌린다
- **severity: medium**
- **위치**: K12, §6 표, "`feat/1-host-adapter`를 install 핵심 PR보다 먼저"
- **주장**: 1a에 넣은 것: `af-host` crate·`HostEvent`·실 host 캡처 fixture(= L-H 하네스 골격 + 모델 호출이 **첫 PR 앞**에 필요)·L-D 러너(스크립트 agent·투영 digest·C01–C18)·`conformance.json`·`host_compat`·`actor` 스키마·`status` 카드·팀 pin(스키마·validator·pin·`team_pin_changed`·exclude 패턴 변경 + #270 guard 재작성)·`continue --take-over`·`blocked(attempt_held)`·`install --hosts none`·kit.json 스키마 확장. packaging §7.1의 1a 정의는 "Claude host 프로젝트가 Landlock 아래 fixture reviewer로 `done`에 닿는 수직 경로"다. 이 중 수직 경로에 **필요한** 것은 adapter 경계·generic mode·`host_compat` 기록뿐이고 나머지는 경로를 늘린다. 1-2·1-3·1-5의 미해결 정의를 1a에 넣으면 PR이 설계 토론으로 멈춘다.
- **근거**: multi-host.md:25·:345-366; packaging-install.md:381·:383-404; multi-work.md:270-282(1a multi-work-recovery PR이 takeover 소유).
- **대안**: 1a = `af-host`(`{claude, generic}`)·`HostEvent` 규칙 1–6(fixture는 문서 기반 수기 + 캡처 1세트)·`install --hosts none`·`host_compat{host, registered: bool}`(등급 없음)·`actor.host`. 1b = L-D 러너·투영 정의·C01–C18·`conformance.json`·`status` 카드 등급·팀 pin·`doctor`. takeover는 R13 multi-work-recovery PR 소유로 이관.

### 1-21. §0.1·§12 외부 사실 정정(low, 묶음)
- **severity: low**
- (a) Codex matcher 9종에 `PostModelRequest`는 없고 `PreCompact·PostCompact·SessionStart·SessionEnd·SubagentStart·SubagentStop`이 있으며 `UserPromptSubmit`이 **존재**한다 → §3.5 Codex 열·§12 1항·midrun D-R19 "Codex 미등록(UserPromptSubmit 없음)" 전제를 1b에서 갱신. (b) Codex PostToolUse payload에 `session_id`·`permission_mode`(Claude와 같은 enum)·`transcript_path`·`turn_id`가 required → §3.2 `session_id` 동사의 Codex 출처를 payload로, `authorized_by.source.ref`에 `turn_id` 가능. (c) Codex worktree용 `hooks_config_folder_override`가 root checkout의 hooks 폴더를 가리킬 수 있어 int ws의 `.codex/hooks.json`이 **읽히지 않을 수 있음** `[추정]` → P17(int ws 등록 digest)의 Codex 행은 1b 실측 항목. (d) Pi `defaultProjectTrust: "always"`는 headless에서 `--approve` 없이 보호 자원을 로딩하는 세 번째 경로 → §12 Pi 항 정정. (e) OMP `--trusted-extension`은 `-e`·`--hook`과 병용 불가·symlink 해석 → 3단계 OMP worker argv에 `-e` 금지. (f) doctor "trust: Claude 해당 없음" → 대화형 Claude는 workspace trust 수락 전 모든 settings 파일 hook 보류(§0 표). (g) `.claude/settings.local.json`은 tracked이거나 `.claude`가 symlink면 repository-supplied 취급 — 1-4 대안의 거부 조건.

### 1-22. 공격면 보강(low, 묶음)
- **severity: low**
- (a) `hosts.allowed`·host 감지는 `_HOST_HINT_ENV`(에이전트가 바꿀 수 있는 env) 기반이라 "편의 거부"이지 경계가 아님을 §8에 적는다(자기 신고 금지 원칙과의 관계 명시). (b) OMP는 `.claude`·`.codex` 디렉터리의 rules·skills·MCP를 상속하므로 저장소가 심은 `.claude/settings.json`의 **MCP**가 OMP 세션에서도 돈다 — reviewer 격리 `--no-extensions`로는 MCP 상속이 꺼지는지 미확인 `[추정]` → 1b probe 항목. (c) `conformance.json`·팀 pin validator의 "절대 경로·키 금지"는 정규식이 아니라 스키마(allowlist 키)로.

---

## 2. AGENTS.md 대조(요약)
- lifecycle 면제 4동사·사전 차단 2규칙: **위반 없음**(`--take-over`는 옵션, `hook`·`doctor` 비면제). 단 1-3의 `attempt_held`는 blocked enum 추가이자 세션 identity를 요구해 "손상·미지원을 빈 상태로 읽지 않음"과는 무관하지만 INV-1과 충돌.
- 자기 신고: `hosts.allowed`·`require_host_grade: full`(등록 기준)·`_HOST_HINT_ENV`가 **거부** 조건에 쓰이는 것은 "완료 증거"는 아니나 자기 신고를 정책 입력으로 쓰는 첫 사례 — 1-5·1-22(a)로 표시 전용으로 좁힌다.
- 4등급: adapter·생성 TS (i), provider CLI (iv), `conformance.json` 배포 자산 — 분류 일치. `install --hosts auto`의 PATH 탐색은 G6 배제 규칙이 전제(제안서가 명시).
- 측정: `default` 승격 없음, OMP·Pi worker/reviewer는 측정 뒤 — 일치.
- 원장 처분: #295·#326 표기 정정 필요(1-10).

## 3. 결정 항목 판정

| # | 항목 | 판정 | 조건·사유 |
|---|---|---|---|
| D-H1 | `af-host` crate, `af-core` 의존 금지 | **채택** | 1-12: 코어 레코드의 host 필드는 enum import가 아니라 검증 테이블로 |
| D-H2 | generic degraded mode 1a 포함 | **수정 후 채택** | 1-8 delta 보강(binding·bound 검사·guidance·R2 비보장), 1-18 `--ci` ↔ `--hosts none` |
| D-H3 | 등급 = 릴리스 측정 `conformance.json` 내장 + probe, 표시 전용 | **수정 후 채택** | 1-5: 버전 범위를 등급 키에서 제거, `unknown`은 거부 입력 아님, 라벨 `registered/observed` |
| D-H4 | 이식형 등록 1b Claude만, 기본 P6 | **수정 후 채택** | 1-4: 1a 기본 등록을 `settings.local.json`(tracked·symlink면 거부)로; D-M3과 단일 결정 |
| D-H5 | `.agent-flow/team.yaml` tracked + `/.agent-flow/*` exclude | **수정 후 채택** | 1-15 composition digest 제거; #270 guard 재작성·`.agent-flow/` 디렉터리가 모든 checkout에 생기는 영향(#314 allow-list로 성립) 명시 |
| D-H6 | `kit.min_version`만, 상한 없음 | **수정 후 채택** | 1-15: digest pin이 상한으로 작동하지 않게; semver pre-release 순서 명시 |
| D-H7 | `blocked(attempt_held)` + `continue --take-over` + `attempt.taken_over` (1a) | **기각** | 1-3: INV-1 비계산(D-R5), R13 D-M2와 플래그·fact 충돌 → R13 binding takeover 하나로 합치고 attempt 회전은 그 결과 |
| D-H8 | 기계 간 이어받기 1단계 미지원, 6단계 `import` | **채택** | — |
| D-H9 | L-H 1b 범위 Claude(`-p`·`--bare`)·Codex·OMP | **채택** | 1-13: n≥3·허용 집합 oracle·`inconclusive` 추가 |
| D-H10 | `actor.user` uid+login, git identity 관측, 익명화 옵션 | **수정 후 채택** | 1-16: 기본 `uid`, email·login opt-in, transcript 경로 digest |
| D-H11 | Codex reviewer hook 비활성 플래그 실측 뒤 확정 | **채택** | 1-11: `--ignore-user-config`는 `$CODEX_HOME/config.toml`만; trust 미부여 자체가 비실행 조건임을 실측 항목에 포함 |
| D-H12 | CI worker `--bare` 명시, degraded 기록 | **채택** | 1-18·1-9: `--ci`는 `--hosts none` 기본, `--budget`은 reviewer에만 적용됨을 명시 |
| D-H13 | OMP·Pi 1단계 session만 | **채택** | 1-19: reviewer 자격 host 필수를 R12 문안에 |
| D-H14 | `require_host_grade` 기본 `degraded` | **수정 후 채택** | 1-5·1-10: `unknown` 통과, `full`은 등록 기준이라 hook 실행을 보장하지 않음을 명시, #295 변경 표기 |
| D-H15 | `unrecognized_payload` 키·digest만 | **채택** | 1-14: 침묵 탐지는 ledger 교차 검증으로 보완 |

핵심 결정 K에 대한 판정: K1·K6(투영 digest)·K7/K8(등급 stale)·K9(tracked 등록)·K10(take-over)은 **수정 필수**; K2·K4·K5·K11·K12는 **보강**(1-6·1-7·1-8·1-16·1-20); K3은 채택(1-12 체크리스트 추가).


## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).

대상: docs/design/proposals/multi-host.md (r0 — 새 요구 R12: Claude Code·Codex·OMP·Pi·기타 host에서 같은 워크플로가 같은 결과를 내고, 회사 동료들과 팀으로 안정적으로 쓰는 설계).
사용자 요구 원문 취지: "Claude 혹은 Codex, OMP, Pi 등 기타 여러 에이전트에서도 안정적으로 동작되게. 프로덕트 수준으로 회사 동료들과 사용할 것."
근거: docs/design/agent-flow-v2-design.md(정본 v2.6), docs/design/proposals/*.md(특히 packaging-install r1, multi-work r0 — R13과 겹치는 take-over·팀 등록 파일·동시 run), docs/regression-ledger/v2-mapping.md, /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·hooks·tests; 읽기 전용, 실행·import 금지). 외부 사실 주장(Claude hooks payload, Codex hooks·trust, OMP, Pi)은 제안서가 인용한 URL·소스를 확인 가능하면 확인하고, 불가하면 `[추정]`으로 표시.

공격할 것:
1. "정확성은 host에 없다"(K1)가 실제로 성립하는가 — host 차이가 Decision에 새는 경로(usage 수집 차이 → 예산 blocked, render 미주입 → 에이전트가 recorder를 못 부름 → wait, reviewer launcher host 의존, Codex PostToolUse 등). degraded mode에서 사용자가 체감하는 품질 저하가 "run 허용 불변"으로 덮이는가.
2. adapter 계약·HostEvent 정규화 7규칙이 원장 계약(#195·#196·#160·#203·#319·#327·#328·#326)과 정합한가, 새 host 추가 절차가 실제로 adapter+fixture+conformance만으로 닫히는가.
3. conformance L-D/L-H 판정이 기계적으로 가능한가(host-불변 ledger 투영 digest의 정의), 등급 산출·`assets/conformance.json` 내장이 stale해지는 문제, host 버전 회귀 감지 현실성.
4. 팀 사용: 팀 pin 파일·exclude 패턴(D-H5)과 정본 §10.4·R13 D-M3(공유 등록 파일 false block)의 충돌, `kit.min_version`, 동료 간 다른 kit/host 버전, take-over(D-H7, R13 INV-7과 중복·모순 여부), 감사 필드의 개인정보.
5. AGENTS.md 위반(lifecycle 면제 4동사, 사전 차단 2규칙, 자기 신고 증거, 실행 파일 4등급 — provider CLI·host 설정 비조작), 공격면(host별 hook 우회·payload 위조·`--bare`·trust 조작).
6. 1a 범위(host 중립 기반 4종 + `feat/1-host-adapter` PR)의 현실성, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄·URL) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(D-H1–D-H15)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
