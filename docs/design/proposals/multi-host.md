# R12 제안 — 다중 host(Claude Code · Codex CLI · OMP · Pi · generic) 안정 동작: host 중립 코어 · adapter 계약 · conformance suite · 팀 사용 (§0.1·§0.2·§1·§2·§3·§5·§6·§8·§8.2·§8.3·§9·§12·§13·§15·§16·§16.1·§16.2·§17·§18·§18.2·§19·§20·§21 보강)

상태: **r0, 적대적 리뷰 전.** 정본(`agent-flow-v2-design.md` v2.5; 다른 agent가 v2.6으로 개정 중)·AGENTS.md·다른 파일은 이 문서에서 수정하지 않는다. 채택 시 §10의 절 목록을 정본에 반영한다. `.claude/worktrees/` 아래는 건드리지 않는다.
입력: 정본 v2.5(§0·§1·§2·§6·§7.2·§8·§8.2·§8.3·§9·§12·§13·§15·§16·§16.2·§17·§20·§21), 제안 `packaging-install.md` r1(K4·K7·K9·K12, §4.1·§4.3·§4.5·§7·§9·P6·P17)·`composition-graph.md` r1·`stage1-gaps-recommendation.md` r2(G6·G16·D15)·`midrun-conversation.md` r0(K8·K9·§6.2 하네스·D-R1), `AGENTS.md`, 대응표 `docs/regression-ledger/v2-mapping.md`(hooks-host 28행·installer-host 3행), 원장·guard·hook 원문 `references/v1@b421c977/`(읽기 전용: `regression-ledger/ledger.md` #4·#17·#19·#29·#39·#42·#44·#50·#52·#54·#62·#64·#65·#81·#86·#87·#88·#100·#103·#146·#151·#160·#162·#164·#181·#195·#196·#197·#203·#209·#228·#232·#260·#270·#295·#318·#319·#326·#327·#328·#344·#354·#371·#372; `hooks/guard-host-worktree.sh`·`record-command-run.py`·`bind-host-worktree.py`·`show-phase-status.sh`; `tests/test_host_protection_matrix.py`·`test_host_connection_status.py`·`test_host_continue_receipt.py`·`test_record_command_run_hook.py`·`test_installer_single_source.py`·`test_reviewer_launch_policy.py`; `AGENTS.md`·`skills/agent-flow/SKILL.md`), 외부 문서·소스(§0.1 표의 URL). `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음.

**사용자 요구(원문 취지)**: "Claude 혹은 Codex, OMP, Pi 등 기타 여러 에이전트에서도 안정적으로 동작될 수 있게끔 설계. 프로덕트 레벨로, 나중에 회사 동료들과 같이 쓴다." 즉 (1) 여러 host 에이전트(Claude Code·Codex CLI·OMP·Pi·향후 추가 host)에서 **같은 워크플로가 같은 결과**(완료 판정·경계·ledger 기록·비용 기록)를 내야 하고, (2) **팀**(동료 여럿, host·kit 버전 혼재, 공유 저장소)에서 안정적으로 쓸 수 있어야 한다.

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 § |
|---|---|---|
| K1 | **정확성은 host에 없다.** 완료 판정(`done` 전제·`evidence.verify`·reviewer 2+·`evidence.spec`)·경계 판정(3축 leader drift·보호 집합)·INV-1~6은 **제어기 관측과 ledger만**으로 계산되며 host hook의 유무·종류·버전을 입력으로 갖지 않는다(이미 원칙 1·2·§9가 함의하는 것을 R12로 명문화). host가 기여하는 것은 세 가지뿐 — **편의**(사전 차단·render 재주입·안내), **라우팅**(spool·guidance), **관측 품질**(usage·session id·exit code 밀도) — 이고 어느 것도 gate 입력이 아니다. 따라서 "host 차이가 완료 판정을 바꾸는 코드 경로"는 **존재하면 결함**이다(guard `test_decision_is_independent_of_host_adapter`) | §2 |
| K2 | **degraded mode는 정식 상태다.** hook이 전혀 없는 host(generic; Claude `--bare`; hook trust 미부여 Codex; 미승인 Pi 프로젝트)에서도 `af` CLI만으로 `start → … → done`에 닿고 **같은 host-불변 ledger 투영**을 낸다. 빠지는 것은 열거된 `degraded_delta`뿐(사전 차단 0·tripwire 0·spool 0·render 재주입 0·guidance 0·usage null) — 그 밖의 차이는 conformance 실패다. 사용자에게 보이는 차이는 `status` 카드 한 줄과 배너 | §2.3 |
| K3 | **host adapter = 바이너리 안의 닫힌 enum**(§13 (i) kit 소유; 동적 로딩·플러그인 없음). 인터페이스는 10개 동사(register·unregister·map_event·normalize·session_id·exit_code·inject_render·spawn/resume/cancel·reviewer_argv·collect_usage) + capability 선언(`required`/`optional`) + probe. 새 host = 새 adapter + payload fixture + conformance 통과 + 원장 처분표 — 코어 변경 0 | §3 |
| K4 | **payload 정규화 계층 `HostEvent`**가 유일한 host→코어 입구다. 규칙 7개(exit code 부재 = `null`·bool 비수용 #196, 명령 키 우선순위 #319, tool 이름 정확 일치 alternation #195, 명시 성공만 0 #160, `host`는 `--host` 인자와 등록 파일 일치 시만 #328, 판정기 예외 = 허용 #203·#88, `updatedInput`/명령 rewrite 금지 #327). 정규화 결과는 host 필드를 뺀 **같은 바이트**여야 한다 | §3.3 |
| K5 | **§8.2 표를 5열(Claude·Codex·OMP·Pi·generic)로 확장하고 정정**: Claude PostToolUse에도 exit code 필드가 없다(성공 = `tool_response{stdout,stderr,interrupted:false}`, 실패 = `PostToolUseFailure.error` 문자열 `Exit code N` — 문서 확인; 그래서 v1 `bind-host-worktree.py:38-52`가 "성공 이벤트"로 보조 판정했다). "exit code 있음/없음"은 host 차이가 아니라 **모든 host에서 untrusted 관측**이며 gate 입력이 아니다(#102·#326) | §3.5 |
| K6 | **conformance suite 두 층**: **L-D(결정적, 자동 CI)** = host별 실제 payload fixture → `af hook … --host h` → 정규화 fact·spool 바이트·exit code·stdout JSON이 canonical 기대값과 동일 + 시나리오 C01–C18을 스크립트 agent로 돌려 **host-불변 ledger 투영 digest**가 host·generic 간 동일; **L-H(실 host, 수동 트리거·`AF_JOB_BUDGET_USD`)** = 실제 CLI로 같은 카탈로그를 돌려 fact 경로가 oracle과 일치(모델 비결정성 때문에 바이트가 아니라 **경로** 동일) + 새 payload 캡처(v1 `tools/host-smoke --capture` 계보) | §4 |
| K7 | **호환 등급 full / degraded / unsupported**는 산출 규칙이 기계적이다(required capability ∧ L-D ∧ L-H ∧ delta ⊆ allowlist). kit 릴리스가 측정한 등급을 `assets/conformance.json`(host·버전 범위·fixture digest)로 **내장**하고, `start`가 관측 host 버전을 대조해 `run.created.host_compat{host, version, grade, measured}`를 기록한다. 측정 범위 밖 버전은 `grade: unknown(stale)` + 배너 — **run 허용은 바꾸지 않는다**(#295 카드 원칙 그대로). `doctor`(1b)·`status` 카드에 표시 | §4.4·§4.5 |
| K8 | **host 버전 회귀 감지** = (a) fixture 재캡처 수동 job(`host-canary`) → L-D 재실행 → `conformance.json` 갱신은 kit 릴리스; (b) 설치 시 provider 경로·버전 pin(§13 (iv), 차단 없음)과 `conformance.json` 범위 대조 → stale 경고; (c) 세션 중 payload 모양 변화는 정규화 실패 → spool에 `unrecognized_payload` 1건(차단 없음, 관측 전용) | §4.6 |
| K9 | **팀 = clone별·사용자별 설치본 + 커밋된 pin 파일.** 설치본(`<common>/agent-flow/kit/`)·runtime root·상태 루트는 공유하지 않는다(#164·#6·#161 그대로). 팀이 공유하는 것은 **tracked pin 파일 하나**(`kit.min_version`·profile·composition id+digest·policy envelope·host 최소 등급; 잠정 `.agent-flow/team.yaml`, D-H5)와 custom composition 파일이며, `start`가 1회 읽어 `bundle.pinned.team{blob_oid, digest}`로 pin한다(INV-1). host 등록 파일은 기계 로컬(P6)이 기본이고 Claude만 1b에 `${CLAUDE_PROJECT_DIR}` 이식형 옵션(D-H4) | §5.1·§5.2 |
| K10 | **run 이어받기**: 같은 clone 안에서 다른 host·세션이 잇는 것은 **attempt 회전**으로만 허용 — `continue --take-over`가 `attempt.taken_over{from{host,session}, to{host,session}, authorized_by}`를 기록하고 이전 token을 폐기(INV-4). 다른 clone·기계로의 이전은 1단계 미지원(6단계 `import`). 같은 clone을 여러 uid가 쓰는 것은 runtime root 소유 검사로 `start` rc 2. 동료들이 각자 clone에서 동시에 돌리는 것은 구조상 간섭 없음(repo-local runtime root·사용자별 상태 루트) | §5.3·§5.4 |
| K11 | **감사(I3)는 host를 적는다**: `actor{kind, host, host_version, session_id, user{uid, login}}`를 `run.created`·`worker.started`·`approval.*`·`attempt.taken_over`에, `authorized_by.source{kind: host_transcript\|harness\|ci, ref}`에 host별 참조(Claude `transcript_path`, Codex `thread-id`, OMP·Pi session id, generic null) — **gate가 아니라 감사 전용**(#162 "machine proof 없음" 불변). 비밀정보: host 설정은 읽기 전용·일반 파일만(#295·#44), trust 상태를 쓰지 않음, 팀 pin 파일에 절대 경로·키 금지 | §5.6·§5.7 |
| K12 | **1a 범위는 Claude 유지**하되 host 중립 기반 4종을 1a에 깐다: adapter 경계(`af-host` crate, `{claude, generic}`)·`HostEvent` 정규화 + fixture 코퍼스·generic degraded mode(`install --hosts none`)·L-D conformance 러너(스크립트 agent)·`host_compat`·`actor.host`. 1b: Codex·OMP adapter·L-H 하네스·`doctor` 등급·팀 등록 옵션. 3단계: spawned worker per host·Codex bridge(G16)·OMP `--trusted-extension` 격리. 이후: Pi adapter(conformance 통과 조건부). AGENTS.md는 수정 불필요(선택 부기 1줄, §10) | §6 |

---

## 0.1 이 라운드에서 확인한 외부 사실 (host 4종)

컨테이너에서 `developers.openai.com`·`codex.danielvaughan.com`은 DNS 해석 불가였다. Codex는 **GitHub 소스**(`openai/codex` @ `124e4e5`)를 code search·raw로 읽었고, Claude·OMP·Pi는 공식 문서·README를 읽었다. 공식 문서를 못 본 항목은 `[추정]`.

| host | 확인한 것 | 출처 |
|---|---|---|
| **Claude Code** | hook 이벤트 집합에 `SessionStart`·`UserPromptSubmit`·`PreToolUse`·`PermissionRequest`·`PostToolUse`·`PostToolUseFailure`·`Stop`·`SubagentStart/Stop`·`PreCompact`·`PostCompact`·`SessionEnd`·`WorktreeCreate/Remove` 등 포함. 공통 입력 `session_id`·`transcript_path`·`cwd`·`permission_mode`·`hook_event_name`(+subagent `agent_id`·`agent_type`). **PostToolUse 입력** = `tool_name`·`tool_input`·`tool_response`·`tool_use_id`·`duration_ms`; Bash의 `tool_response`는 `stdout`·`stderr`·`interrupted`·`isImage` — **exit code 필드 없음**; 실패는 `PostToolUseFailure`의 `error` 첫 줄 `Exit code N`. exit 0 = 통과(stdout JSON 파싱), **2 = 차단**(stderr가 사유), 그 밖 = 비차단 오류. JSON 출력 `decision: block`·`hookSpecificOutput{permissionDecision: allow\|deny\|ask\|defer, additionalContext}`. **같은 이벤트의 hook은 병렬 실행**, command 기본 timeout 600s(UserPromptSubmit 30s, SessionEnd 1.5s). 설정 위치 `~/.claude/settings.json`·`.claude/settings.json`(repo 공유 가능)·`.claude/settings.local.json`(gitignored)·managed·plugin `hooks/hooks.json`. matcher = 정확 일치/`\|` 목록/정규식; SessionStart matcher는 `startup\|resume\|clear\|compact\|fork`. **`-p` 세션은 trust 대화 없이 폴더를 trusted로 보고 저장소의 `.claude/settings.json` hook을 실행한다**; `--bare`는 hook·skill·CLAUDE.md·MCP 자동 탐색을 **건너뛰며** "향후 `-p`의 기본값이 될 예정". `--output-format json`에 `total_cost_usd`·`session_id`; `--resume <id>`·`--continue`; `--max-budget-usd`; SIGTERM → rc 143 + SessionEnd hook. Stop 입력 `stop_hook_active`·`last_assistant_message`; PreCompact `trigger: manual\|auto`·`custom_instructions`; SessionStart 출력 `additionalContext`·`CLAUDE_ENV_FILE` | https://code.claude.com/docs/en/hooks , https://code.claude.com/docs/en/headless |
| **Codex CLI** | `codex-rs/hooks` crate 존재: `HOOK_EVENT_NAMES_WITH_MATCHERS: [&str; 9]`가 `"PreToolUse"`·`"PermissionRequest"`·`"PostToolUse"`·`"PostModelRequest"`로 시작하고 주석이 "tool, compaction trigger, session-start source, session-end reason"에 대해 matcher를 받는다고 적음(Stop·compact·session-start·session-end 계열은 `events/stop.rs`·`events/compact.rs`로 확인, 나머지 정확한 이름은 `[추정]`; `UserPromptSubmit` 상당은 **미확인**). PostToolUse command 입력 스키마 required = `tool_name`·`tool_response`(**타입 미지정** `true`)·`tool_use_id`(+`hook_event_name`·`cwd`·`model`); PreToolUse 출력 `hookSpecificOutput{permissionDecision: allow\|deny, permissionDecisionReason(deny면 필수), updatedInput}`, `continue:false`는 PreToolUse에서 거부. 설정: config 폴더의 `hooks.json`(`$CODEX_HOME/hooks.json`; 프로젝트 `.codex/hooks.json`은 v1 등록 위치·검색 결과로 `[추정]`)·`config.toml [hooks]`·plugin `hooks/hooks.json`; feature flag `[features] hooks`(legacy alias `codex_hooks`); **hook trust 영속 필요**(TUI `startup_hooks_review`), 우회는 `--dangerously-bypass-hook-trust`(exec에서도 global 인자); 관리자 `requirements.toml allow_managed_hooks_only`. `codex exec`: `--json` JSONL 이벤트 `thread.started{thread_id}`·`turn.started`·`turn.completed{usage{input_tokens, cached_input_tokens, cache_write_input_tokens, output_tokens, reasoning_output_tokens}}`·`turn.failed{error}`·`item.started/updated/completed{item}`·`error`; item `command_execution{command, aggregated_output, exit_code?, status: in_progress\|completed\|failed\|declined}`·`file_change`·`agent_message`·`reasoning`·`mcp_tool_call`·`collab_tool_call`·`web_search`·`todo_list`; `codex exec resume [SESSION_ID] [--last]`; `--ephemeral`·`--ignore-user-config`·`--ignore-rules`·`--output-schema`·`-o/--output-last-message`·`--skip-git-repo-check`; 공통 `-s/--sandbox read-only\|workspace-write\|danger-full-access`·`--dangerously-bypass-approvals-and-sandbox`(`--yolo`)·`--approve-for-me`·`-C/--cd`·`--worktree`·`--add-dir`·`-m`·`-p/--profile`. `project_doc_max_bytes` 기본 32KiB. legacy `notify` payload `{"type":"agent-turn-complete","thread-id","turn-id","cwd","input-messages","last-assistant-message"}`. hook 실행은 core(`core/src/hook_runtime.rs`)라 `exec` 경로에서도 돈다 `[추정]`(실측 필요). `external-agent-migration/hooks_cla.rs`가 Claude hook 설정을 Codex로 이관한다 | https://github.com/openai/codex (`codex-rs/hooks/src/lib.rs`·`engine/output_parser.rs`·`engine/discovery.rs`·`schema/generated/post-tool-use.command.input.schema.json`·`legacy_notify.rs`, `codex-rs/exec/src/{cli,exec_events}.rs`, `codex-rs/utils/cli/src/{shared_options,sandbox_mode_cli_arg}.rs`, `codex-rs/features/src/legacy.rs`, `codex-rs/config/src/config_toml.rs`) |
| **OMP (oh-my-pi)** | 이름 후보: (a) `can1357/oh-my-pi` — Stencil Labs(Can Bölük)의 **pi fork**, 바이너리 `omp`, 설치 `omp.sh/install`·brew·`bun install -g @oh-my-pi/pi-coding-agent`·nix·mise; v1 원장의 OMP(`.omp/extensions/agent-flow-hooks.ts`, `pi.on(...)`, `~/.omp`)와 일치 → **채택**. (b) 다른 "OMP" 후보 없음. 확장: 프로젝트 `<cwd>/.omp/extensions`(cwd만, 조상 탐색 없음), 사용자 `~/.omp/agent/extensions`(`--profile`이면 `~/.omp/profiles/<name>/agent/extensions`); hook 팩토리 `<cwd>/.omp/hooks/pre\|post/*.{ts,js}`(= `pi.on`을 부르는 TS 모듈, `--hook`은 `--extension` alias); 이벤트 `tool_call`(`{block:true, reason}`; **handler 오류·timeout은 fail-closed 차단**, 기본 30,000ms `extensionHandlers.toolCallTimeoutMs`)·`tool_result`(content/details/isError 패치·`additionalContext`)·`session_start`·`session_shutdown`·`context`·`before_agent_start`·`input`·`turn_start/end`·`session_before_compact`/`session_compact`·`tool_execution_*`·`tool_approval_requested/resolved`·`before_subagent_spawn` 등; **exit code 개념 없음**; 확장은 in-process·비sandbox; "OMP does not ask for per-directory trust before loading project inputs"(`ctx.isProjectTrusted()` 항상 true). CLI `-p/--print`·`--mode text\|json\|rpc\|acp\|rpc-ui`·`--session [id]`(=`--resume`)·`-c/--continue`·`--no-session`·`--session-dir`·`-e/--extension`·`--no-extensions`·`--trusted-extension <abs>`(정확 allowlist, 탐색 우회)·`--approval-mode always-ask\|always-ask-cached\|write\|yolo`·`--yolo`·`--max-cost`(초과 rc 3, JSON `cost-gate`)·`--profile`. README: `.claude`·`.cursor`·`.codex` 디렉터리의 rules·skills·MCP를 읽음. usage/cost 필드는 문서에 없음 `[추정]`(pi 계보라 `message_update.usage` 유사 `[추정]`) | https://github.com/can1357/oh-my-pi (README, `docs/extensions.md`·`extension-loading.md`·`hooks.md`·`cli-reference.md`) |
| **Pi** | 이름 후보: (a) `badlogic/pi-mono` `packages/coding-agent` — Mario Zechner의 pi coding agent, 바이너리 `pi`, npm `@earendil-works/pi-coding-agent`(README; 입력의 `@mariozechner/…`는 구이름 `[추정]`), Node ≥ 22.19 — OMP의 upstream → **채택**; (b) Inflection "Pi" 등 비코딩 챗봇 → 제외. 확장 `~/.pi/agent/extensions/*.ts` + 프로젝트 `.pi/extensions`(**trust 게이트**); 이벤트 `input`·`before_agent_start`·`agent_start/end`·`turn_start/end`·`context`·`context_with_system`·`tool_call`(`{block:true, reason}`; handler 실패 = 차단 fail-safe)·`tool_result`(chain)·`session_start/shutdown`·`project_trust`·`message_end`; `pi.registerTool/registerCommand`; "extensions load in interactive, RPC, JSON, and print modes". CLI `-p/--print`·`--mode text\|json\|rpc`·`--session <path\|id>`·`-c`·`-r`·`--no-session`·`--session-dir`/`PI_CODING_AGENT_SESSION_DIR`·`-e`·`-ne/--no-extensions`·`-t/--tools`·`--approve`/`--no-approve`. **trust 모델**: `.pi/settings.json`·`.pi/mcp.json`·`.pi/extensions`·`.pi/skills`·`.pi/prompts`·`.pi/themes`·`.pi/SYSTEM.md`·`.agents/skills`가 게이트 대상; 결정 순서 CLI override → user 확장의 `project_trust` 이벤트 → `~/.pi/agent/trust.json` → `defaultProjectTrust`(기본 `"ask"`); **print/json/rpc 모드는 프롬프트를 못 띄우므로 override·저장 결정이 없으면 보호 자원을 건너뛴다(사실상 untrusted)**; 확장은 in-process·비sandbox. 세션 `~/.pi/agent/sessions/`(cwd별); `--mode json` 헤더 `{"type":"session","version":3,"id","timestamp","cwd"}`, 이벤트 `agent_start`·`turn_start/end`·`message_start/update/end`·`tool_execution_start/update/end{toolCallId, result, isError, durationMs}`·`agent_end`·`compaction_start/end`; usage는 `message_update.usage{input, output, cacheRead, cacheWrite, totalTokens, cost{…}}` | https://github.com/badlogic/pi-mono (`packages/coding-agent/README.md`, `docs/extensions.md`·`cli.md`·`security.md`·`json.md`·`sessions.md`) |
| **v1 원문** | `record-command-run.py`: `COMMAND_TOOLS = (bash, shell, run_terminal_cmd, execute_command, local_shell, terminal)`(소문자 비교), `_COMMAND_KEYS = (command, cmd, script, shell_command)`, `_EXIT_CODE_KEYS = (exit_code, exitCode, returncode, return_code)`, bool은 `None`, `--host <claude\|codex\|omp>` 정확 일치만. `bind-host-worktree.py:38-52`: Claude 성공 이벤트 = `PostToolUse ∧ tool_name=="Bash" ∧ tool_response{stdout:str, stderr:str, interrupted:false, isImage:false} ∧ exit code 키 없음`. `guard-host-worktree.sh`: 판정기 예외 = exit 0(데드락 방지). `test_host_protection_matrix.py` docstring: fixture는 `tools/host-smoke/run.py --capture`가 **실제 host에서 잡은** hook stdin(Claude·Codex)·extension 이벤트(OMP); "host가 tool 이름이나 결과 모양을 바꾸면 여기서 보호가 빠진 것이 드러난다". `test_installer_single_source.py:1045`: OMP v17.2.1은 foreground 성공에서 `exitCode` 생략 → 명시 성공만 0. v1 `AGENTS.md`: "OMP is host/controller only and is excluded from the reviewer provider pool". `test_reviewer_launch_policy.py`: Claude reviewer argv `-p --safe-mode --permission-mode plan --no-session-persistence`, Codex `exec --ephemeral --ignore-user-config -c project_doc_max_bytes=0 -c skills.include_instructions=false --sandbox danger-full-access --cd <root>` | `references/v1@b421c977/` |

정본 §21의 미검증 두 항목이 문서로 좁혀진다: "`-p` 모드에서 SessionStart/PreCompact hook 실행 여부" → **`-p`는 설정 파일 hook을 실행한다(`--bare` 제외)**; `system/init` 앞에 SessionStart hook의 `hook_started/progress/response` 이벤트가 스트림된다고 문서가 적으므로 SessionStart는 `-p`에서 돈다(PreCompact는 `[추정]`). "Codex headless hook 실행" → hook 엔진이 core에 있어 `exec`에서도 돌 것으로 보이나 **실측 필요**(`[추정]`, L-H smoke).

---

## 1. 요구·제약

### 1.1 정본 §0.1에 추가할 R12 문안

| # | 요구 |
|---|---|
| R12 | 같은 워크플로는 host(Claude Code·Codex CLI·OMP·Pi·hook 없는 generic·향후 추가 host)와 무관하게 **같은 완료 판정·같은 경계 판정·같은 ledger 기록·같은 비용 기록 규칙**을 낸다. 정확성(INV-1~6·`done` 전제·verify·review·leader 3축 판정)은 host hook의 유무·버전에 의존하지 않으며, host가 기여하는 것은 편의(사전 차단·render 재주입·안내)·라우팅·관측 품질(spool·usage·session id)뿐이고 어느 것도 gate 입력이 아니다. host는 닫힌 adapter 집합으로만 붙고(capability 선언 + probe 실측 + conformance 통과), 호환 등급(full/degraded/unsupported)이 `doctor`·`status`에 **표시만** 된다. 팀(동료별 host·kit 버전 혼재, 공유 저장소)에서 설치본은 clone·사용자별이고 공유는 커밋된 pin 파일로만 전파되며, 한 run의 host·세션 간 이어받기는 attempt 회전(token 폐기·감사 기록)으로만 허용한다 |

§0.2 I11("호스트 차이를 흡수하는 capability 선언")은 R12의 하위 항목이 된다 — 비고를 "R12 §3.4; 근거 예시(Codex PostToolUse exit code 없음)는 모든 host에 일반화(K5)"로 바꾼다. I2(다중 사용자)·I3(감사)·I8(공급망: host 등록 digest)·I12(승인 지점)와 교차한다.

### 1.2 정본이 이미 정한 것(전제, 변경 불가)
- 원칙 1: gate는 harness/profile이 고정한 것만; 원칙 2: host 세션은 제어기가 아니다(1라운드 F3), worker 쪽 기록은 spool(untrusted); 원칙 3: `render(ledger, step)`; 원칙 5: 복구 명령 항상 통과; 원칙 7: arm과 제품은 같은 코드.
- §2 계층 계약 "Host → Control: `af` 명령만. host는 ledger를 직접 읽지 않는다(projection만)". §6 `record` 동사 없음, hook은 spool에만 append·항상 exit 0, `hook <name> [--host h]`는 면제 밖, 등록은 `<common>/agent-flow/kit/bin/af` 절대 경로(shell-quoted). §7.2 사전 차단 2규칙, 판정기 예외 exit 0, write_scope 강제는 OS sandbox에서만, 1단계 `enforcement: none` 명시 무강제(D15).
- §8.1 worker 계약(reserve→start→observe→cancel→collect), "bound 상태 없음", `worker.turn_started`는 첫 spool 레코드 또는 transcript 첫 이벤트. §8.2 "capability가 `required`인데 없으면 worker로 쓰지 않는다(reviewer로는 가능)"; **capability probe는 #295 host_connection 카드와 별도**. §8.3 SessionStart·PreCompact에서 `render` 재주입, token 없으면 빈 출력(#232·#344).
- §9 `evidence.command(trust=untrusted)`는 gate 입력이 아니다(#102·#326·#181); gate는 제어기 verify 재실행; Stop hook은 ledger fact만 읽는다(#228); Claude native subagent 쓰기는 부모 attempt 귀속 + `actor.agent_id`.
- §13 4등급: adapter·생성 host 자산(OMP TS)은 (i) kit 소유; provider CLI는 (iv) 경로 pin + 버전·digest 기록, **차단 없음**; hook integrity는 MANAGED 목록(kit.json `managed_hooks`·`host_registrations`)과 기록 비교(#100·#103, P17). §15 install은 활성 run 중 차단. §16 공유 runtime root 금지(`~/.moru/core`식), run은 단일 repo. §16.2 `cost.call{kind: worker\|reviewer\|router\|host}`, host 세션 worker는 wrapper 있으면 기록·없으면 `usd=null, status=unobserved`.
- packaging r1: K4(설치본 git-private)·K7(kit.json schema 2 `host_registrations{host→{file,digest,generated_from?}}`)·K9((i)에 OMP 생성 자산)·K12(1a Claude만, 1b Codex·OMP)·P6(등록은 기계 로컬 절대 경로, `$CLAUDE_PROJECT_DIR` 팀 커밋형 보류)·P17(registered checkout 등록 digest)·§4.5 hook 집합 9종(1a 5종·1b 3종·5단계 1종)·§4.6 managed worktree install rc 0/2.

### 1.3 v1 사실(원장·guard·hook 원문)
- **#295**: 세 host(Claude·Codex·OMP) 연결 카드는 표시만·run 허용 불변·host 설정 읽기 전용·일반 파일만; "세 host 모두 pre-block, tripwire, binding, 명시 재개가 같게 동작한다"(`test_host_protection_matrix.py` — **실제 캡처 payload**로 세 host가 같은 보호에 닿는지 검사; 이것이 v2 L-D의 원형). **#328**: 실행 관측은 `--host` 인자와 등록 파일의 host가 일치할 때만 그 host 행에 귀속. **#327**: Codex는 exit code가 없어 guidance를 runner `continue_receipt`로만 연다(Claude·OMP는 exit code 경로). **#326**: exit code 없는 host 관측만으로는 RED를 통과시키지 않고 `agent-flow run-command -- <argv>`의 실제 결과를 요구 — **host 중립 관측 경로의 선례**(제어기가 직접 띄운 명령의 exit code를 `source: runner`로). **#196**: exit code 부재는 `null`(0 아님), Devin 신호는 `DEVIN_PROJECT_DIR` 아래에서만. **#195**: matcher·command tool 목록은 host가 실제 쓰는 셸 tool 이름 전부, 정확 일치 alternation만. **#160**: OMP는 명시 성공만 exit 0; `before_agent_start` 승인 라우팅은 #162로 폐기. **#181**: hook 없는 세션이 skill 게이트에서 교착하는 경로를 다시 열지 않는다(관측 기반 차단 → 자기신고로 낮춘 롤백) — **degraded mode가 정식 상태여야 하는 원장 근거**. **#44·#62**: Codex broad trust·`trusted_hash` 자동 등록 금지. **#354**: bundled host skill은 Codex implicit catalog 밖(`allow_implicit_invocation: false`, `.agents/skills`). **#344**: Codex reviewer는 `project_doc_max_bytes=0`·`skills.include_instructions=false`. **#209**: reviewer prompt의 skill 사실은 그 reviewer host에서 해석. **#19·#29**: `.codex`/`.omp` worktree·HOME 마커는 프로젝트 루트가 아니다. **#164**: hook runtime·installer를 사용자 전역 공유 runtime으로 중앙화하지 않는다. **#4**: HOME-global 복사는 superseded.
- v1 `AGENTS.md`: "OMP is host/controller only and is excluded from the reviewer provider pool; approve is impossible without 2+ independent reviewers." v1 SKILL.md: 진입은 `/agent-flow`(Claude)·`$agent-flow`(Codex)·`/skill:agent-flow`(OMP); "Native discovery, enablement, project installation, hook trust, invocation, and run participation are separate states; none proves the others succeeded."
- v1 hook 구현은 host별 분기가 **payload 모양**(`tool_name`·`tool_input` 키·exit code 키·OMP 이벤트 객체)과 **등록 위치**(`.claude/settings.json`·`.codex/hooks.json`·`.omp/extensions/*.ts`)에만 있고 판정 로직은 하나였다(`host_write_boundary.py`). v2는 이 분리를 adapter 경계로 **이름 붙이고 guard로 고정**한다.

### 1.4 AGENTS.md "하지 않을 것"과의 대조
- 사전 차단 2규칙·lifecycle 면제 4동사: 불변. adapter는 규칙을 **추가하지 않는다** — host가 다르면 payload에서 명령·cwd·경로를 뽑는 방법만 다르다. generic host는 사전 차단 자체가 없다(hook이 없으므로) — 규칙 수가 줄 뿐 늘지 않는다.
- 자기 신고 금지: host 보고 exit code·spool·usage·`permission_mode`·session id는 전부 관측이며 fact 입력이 아니다(§9). "hook이 돌았다"는 것도 자기 신고가 아니라 spool 관측이고 gate가 아니다(#181).
- 4등급: adapter 코드·OMP/Pi 생성 TS는 (i); provider CLI 경로 pin은 (iv). 미분류 PATH 탐색 없음. host 등록 명령은 절대 경로 shell-quoted(P6) — 1b 이식형 옵션(D-H4)도 `${CLAUDE_PROJECT_DIR}` **+ 고정 상대 경로**이지 PATH 탐색이 아니다.
- 메모리·자동 승격·측정 없이 default 아님: Pi·OMP를 worker/reviewer로 쓰는 것은 conformance **측정**(§4) 통과 뒤에만(원칙 6의 host 버전).

---

## 2. host 중립 코어 원칙

### 2.1 세 층
| 층 | 내용 | host 의존 | 위반 시 |
|---|---|---|---|
| **정확성 층** | `next(ledger, policy)`·`done` 전제·`evidence.verify/test_first/spec/review/tree/integrity`·3축 leader drift·보호 집합·INV-1~6·attempt token·cost ledger 생명주기 | **0** — 입력은 ledger 바이트·policy·제어기 자신의 git/프로세스 관측뿐 | 결함(guard) |
| **편의·라우팅·관측 품질 층** | PreToolUse 사전 차단(2규칙), PostToolUse tripwire·binding·spool, Stop 안내, SessionStart/PreCompact render 재주입, `continue` guidance(`additionalContext`), usage 수집, session id 사전 지정, host subagent 귀속 | host별 capability | degraded(열거된 delta) |
| **금지 층** | host 보고값이 gate·Decision·승인·완료의 입력이 되는 것; host 종류에 따라 Decision이 갈리는 코드 경로; hook 실행 여부로 run 허용을 바꾸는 것(#295·#181) | — | 결함(guard) |

정확성 층이 host에 의존하지 않는 **구조적 이유**: (a) host는 ledger를 쓸 수 없다(원칙 2; hook은 spool만, `record` 동사 없음); (b) `next()`는 ledger·policy만 읽는다(INV-1); (c) gate evidence는 제어기가 커밋된 sha의 clean checkout에서 **직접 실행**해 만든다(§9); (d) 경계 fact는 `continue`의 제어기 git 관측(§7.2)이 만들고 hook의 exit 2는 라우팅 힌트일 뿐이다(§7.2 "1단계 tripwire exit 2는 collect의 라우팅 힌트"). 따라서 host가 바꿀 수 있는 것은 (i) 에이전트가 올바른 동사를 부를 확률(라우팅 품질), (ii) 경계 위반이 **사전에** 막히는가 아니면 `continue`에서 **사후에** 탐지되는가, (iii) 관측 fact의 밀도, (iv) 승인·안내 UX — 넷뿐이다.

### 2.2 host가 기여하는 것 / 기여하면 안 되는 것
| host 제공물 | 쓰는 곳 | 안 쓰는 곳 | 근거 |
|---|---|---|---|
| PreToolUse 차단(exit 2 / `{block:true}` / `permissionDecision: deny`) | 에이전트의 그 도구 호출 1회 | fact·Decision(어떤 fact도 만들지 않음) | §7.2, #88·#203 |
| PostToolUse exit code·stdout·tool 이름 | spool `evidence.command(source=hook, exit_code: int\|null)` → 라우팅("verify를 안 돌렸다")·진단·비용 귀속 | gate(`evidence.verify`는 제어기 재실행) | #102·#326·#196 |
| tripwire 탐지 | collect 라우팅 힌트 | fact(`leader.observed`는 제어기 관측) | §7.2 |
| session id·thread id | `worker.started.session_id`·binding·`actor.session_id`(감사) | token·승인 판정 | §3·#327 |
| SessionStart/PreCompact `additionalContext` | `render` 재주입(편의) | — (없으면 에이전트가 `af status`/`continue` 출력을 읽는다; entry skill 본문) | §8.3 |
| Stop hook | 안내(projection 읽기) | `EVAL-STATUS`·완료(§17 D6) | #228 |
| usage(JSON 결과·`turn.completed.usage`·`message_update.usage`·wrapper) | `cost.call` 확정 | — (없으면 `null`, 0 아님) | §16.2·#260 |
| `permission_mode`·sandbox 모드·trust 상태 | `status` 카드 표시·`worker.started.launch{argv_digest, observed_mode}` 기록 | run 허용·enforcement 판정(`run.created.enforcement`는 제어기 backend 실측) | #295·D15 |
| host 등록 파일 내용 | hook integrity(기록과 다르면 위반) | — | #100·#103 |
| host native subagent id | `actor.agent_id`(귀속) | 별도 attempt(아님) | §9 |

### 2.3 degraded mode — hook이 전혀 없는 host의 최소 보장
**정의**: adapter가 `generic`이거나(hook 등록 0), 등록은 있으나 host가 실행하지 않는 상태(Claude `--bare`, Codex hook trust 미부여·`[features] hooks=false`·`allow_managed_hooks_only`, Pi 미승인 프로젝트, OMP `--no-extensions`). 두 경우를 제어기는 **구분하지 못한다**(hook 실행 여부는 자기 신고·관측 부재로만 안다 — #181) — 그래서 보장은 두 경우에 같아야 한다.

**보장(host 불변)**: `start`·`status`·`continue`·`verify-done`·`abort`가 같은 Decision을 낸다; `evidence.verify`·`test_first`·`spec`·`review`·`tree`·`integrity`는 동일(제어기 실행); `done` 전제 동일; 3축 leader drift는 `continue` 관측으로 동일하게 잡힌다(HEAD·보안 digest 축은 승인 불가·status 축은 `--approve`); INV-3′의 "v2 프로세스 무쓰기"는 hook 없이도 성립(hook은 쓰기 주체가 아니라 탐지 주체); attempt token·reserve-then-spawn·cost 선기록 동일; 복구 명령 통과 동일.

**`degraded_delta`(열거, 이것만 다를 수 있다)**:
| 항목 | full | degraded | 사용자에게 보이는 것 |
|---|---|---|---|
| leader 보호 경로 리터럴·파괴 명령 **사전 차단** | 도구 호출 전 차단 | 없음 → 위반은 `continue`에서 **사후** `leader_status_drift`/`leader_head_drift`/`repo_metadata_tampered`로 탐지(승인 또는 abort) | 배너 "사전 차단 없음 — 위반은 다음 continue에서 blocked" |
| bound int ws tripwire(사후 탐지) | PostToolUse마다 | 없음(위 사후 탐지로 흡수) | 동일 배너 |
| spool `evidence.command(source=hook)` | 있음 | 없음 → "verify를 아예 안 돌렸다" 라우팅 힌트 부재; `worker.turn_started`는 transcript 첫 이벤트 또는 **첫 `af` 호출**로 대체 | `status` 카드 "실행 관측: 없음" |
| binding(세션↔checkout) | hook이 기록 | `af continue`·`status` 호출 자체가 기록(세션 id는 host env·인자로 얻을 수 있을 때만, 없으면 `null`) | — |
| render 재주입(SessionStart/PreCompact) | 자동 | 없음 → entry skill 본문 "매 턴 `af status`"에 의존(압축 뒤 누락 위험은 R2 지표로 측정) | 배너 |
| `continue` guidance(`additionalContext`) | 있음 | `continue` stdout(사람·에이전트가 읽음) | — |
| Stop 안내 | 있음 | 없음 | — |
| usage | 수집 | `cost.call(kind=host, usd=null, status=unobserved)` | `af cost`의 null 비율 |
| 1단계 D15 무강제 모드 | 동일 | 동일 | 동일 |

**등급 표시**: `run.created.host_compat.grade = degraded`, `status` 카드 1줄(#295 형식), `start` 배너 1줄. **run 허용은 바꾸지 않는다** — degraded를 거부하면 #181의 교착(hook 없는 세션이 영구 차단)이 되살아난다. 단 `policy.require_host_grade: full|degraded`(기본 `degraded`)를 팀 pin 파일이 `full`로 올릴 수 있고 그때는 `start`가 rc 2(run 생성 전 거부 — blocked가 아니라 **시작 거부**이므로 복구 명령 통과 원칙과 충돌 없음). CI principal은 Claude `-p --bare`를 **권장**(문서: 결정론·trust 대화 없음)하므로 CI run은 기본 degraded다(D-H12) — 정확성 손실이 없다는 것이 이 제안의 요점이다.

---

## 3. host adapter 계약

### 3.1 배치
- crate `af-host`(packaging K10의 workspace에 추가; `af-boundary`·`af-cli`가 의존). **닫힌 enum** `Host = {claude, codex, omp, pi, generic}` + `ci`는 host가 아니라 principal(§6 `--no-approval`). 동적 로딩·설정 파일로 추가되는 adapter·`host_name` 자유 문자열은 없다(§12 enum 고정·§13 (i)). 새 host는 kit 릴리스다(§3.6).
- adapter는 **IO를 가진다**(hook stdin 읽기·spawn·usage 파싱)가 `af-core`에는 닿지 않는다 — `af-core`가 받는 것은 ledger 레코드뿐(K10 clippy `disallowed-*`로 `af-core → af-host` 의존 금지). `next()`는 `Host` 타입을 import하지 않는다(guard `test_decision_is_independent_of_host_adapter`: 같은 ledger에서 `actor.host`·`host_compat`·`worker.started.host` 값을 전부 치환해도 Decision 동일).

### 3.2 인터페이스(10 동사)
| 동사 | 입력 → 출력 | host별 차이가 사는 곳 | 1단계 |
|---|---|---|---|
| `register(root, mode) / unregister` | 등록 파일 쓰기(managed 항목 merge, custom 보존 #42; 실행 자산 생성 OMP/Pi) → `host_registrations{host→{file, digest, generated_from?, form: machine_local\|portable}}` | Claude `.claude/settings.json`(JSON merge) · Codex `.codex/hooks.json`(+`.Codex/agents/code-reviewer.md`·`.agents/skills` #17·#354) · OMP `.omp/extensions/agent-flow-hooks.ts`(생성, spawn shim) · Pi `.pi/extensions/agent-flow-hooks.ts`(생성) · generic 없음 | 1a Claude·generic / 1b Codex·OMP / 이후 Pi |
| `map_event(hook name) → host 이벤트·matcher` | kit hook 9종(packaging §4.5) → host 이벤트 이름·matcher 문자열 | §3.5 표 | 1a |
| `normalize(raw payload, --host h) → HostEvent` | §3.3 | 키 이름·tool 이름·exit code 키·OMP 이벤트 객체 | 1a |
| `session_id(payload \| env \| stream)` | `Option<String>` + 출처(`payload.session_id`·`CODEX_THREAD_ID`·`thread.started`·pi JSON 헤더) | Claude 사전 지정 가능; Codex 후행 | 1a |
| `decision_out(HostDecision) → (exit code, stdout JSON)` | `allow` → exit 0 / `block{reason}` → Claude·Codex exit 2 + stderr(Codex는 `permissionDecision: deny` + reason `[추정]` 선택) / OMP·Pi shim은 `{block:true, reason}`; **판정기 오류 → 항상 allow**(#203·#88; OMP·Pi는 handler throw가 fail-closed 차단이라 shim이 catch) | exit code vs 객체 | 1a |
| `inject_render(ctx) → 출력 형식` | `additionalContext` JSON(Claude SessionStart/PreCompact/PostToolUse) · OMP/Pi `context` 이벤트 메시지(agent-flow 잔여만 교체 #54) · Codex `[추정]` · generic 없음 | 채널 | 1b |
| `spawn(ws, render, token, env) / resume(session) / cancel(pgid)` | argv 상수(kit 고정, 사용자 편집 불가) + env allowlist + `start_new_session` → `(pid, start_time, pgid, session_id?)` | Claude `-p --session-id … --output-format json`(`--bare` 여부 D-H12) · Codex `exec --json --cd … -s workspace-write` · OMP/Pi `-p --mode json --session-dir <run scratch>`(3단계 probe 뒤) | 3단계(1단계 worker는 host 세션) |
| `reviewer_argv(root, prompt) → argv` | v1 launcher 계약 그대로(#344·§9) + **hook 비활성**(Claude `--safe-mode`; Codex `-c features.hooks=false` `[추정]` D-H11; OMP/Pi `--no-extensions`) | — | 1a Claude·Codex 상수 / OMP·Pi 제외(#30 v1 규칙) |
| `collect_usage(stream \| result) → Usage \| null` | Claude JSON `total_cost_usd`·usage · Codex `turn.completed.usage` · Pi `message_update.usage`(마지막) · OMP `[추정]` · host 세션 wrapper(v1 `claude_usage`) · 없으면 `null` | 필드 이름 | 1a(wrapper)·3단계(spawn) |
| `probe() → CapabilityReport` | §3.4 | — | 1a 최소(버전·경로)·1b 전체 |

### 3.3 `HostEvent` — payload 정규화 계층
```json
{"schema": 1, "host": "claude|codex|omp|pi|generic", "host_version": "2.1.310"|null,
 "event": "pre_tool|post_tool|post_tool_failure|stop|session_start|pre_compact|prompt_submit|unknown",
 "tool": {"class": "command|write|edit|read|other|none", "name_raw": "Bash"},
 "command": "pytest -q"|null, "cwd": "/abs"|null, "paths": ["…"],
 "exit_code": 7|null, "exit_source": "payload|failure_error|stream|none",
 "session_id": "…"|null, "agent_id": "…"|null, "permission_mode": "…"|null,
 "raw_digest": "<sha256 of stdin>"}
```
규칙(전부 L-D fixture로 고정):
1. **exit code**: `_EXIT_CODE_KEYS`(`exit_code`·`exitCode`·`returncode`·`return_code`) 중 정수만; bool·문자열·부재 = `null`(#196). Claude는 PostToolUse에 없으므로 `null`; `PostToolUseFailure.error`의 `Exit code N` 파싱은 `exit_source: failure_error`로 **별도 표기**하고 spool에는 `null` + `failure_hint: N`으로 둔다(소비 쪽이 섞지 않게; v1 "없는 것과 0은 다르다" 유지). OMP `details.exitCode`는 명시 성공만 0, running·timeout은 `null`(#160).
2. **명령 추출**: `_COMMAND_KEYS` 우선순위 고정(#319, 해시 시드 무관). 여러 키가 있어도 같은 명령.
3. **tool 이름**: host별 상수 집합의 정확 일치 alternation(#195). 집합은 adapter 상수이고 OMP/Pi shim은 거기서 생성(구현 하나). 1단계 집합은 v1 6종 + 캡처로 확인되는 이름(Codex 현 tool 이름은 L-H 캡처 뒤 확정 `[추정]`). 모르는 tool 이름의 command 모양 payload는 `tool.class: other` + spool `unrecognized_payload`(차단 0).
4. **host 귀속**: `--host h`가 등록 파일의 host와 같을 때만 `host: h`; 아니면 `generic`으로 기록(#328; recorder가 다른 host 아래 등록되면 managed hook이 아님 → integrity 위반은 §13).
5. **판정기 오류 = allow**: 파싱 실패·예외·timeout은 `event: unknown` + exit 0(#203·#88 데드락 방지). OMP·Pi shim은 `af hook` 자식 프로세스를 자체 timeout(기본 8s, §7.3 예산)으로 감싸고 실패 시 `undefined`(허용)를 돌려준다 — host의 fail-closed 기본(OMP 30s 차단)을 **kit 범위에서만** 뒤집는다.
6. **rewrite 금지**: PreToolUse 출력에 `updatedInput`(Codex)·명령 치환을 **절대 넣지 않는다**(#327 "guard hook은 명령을 rewrite하지 않는다"). deny 사유는 고정 문구 + 경로.
7. **정규화 동치**: 같은 시나리오의 Claude·Codex·OMP·Pi fixture는 `host`·`host_version`·`tool.name_raw`·`session_id`·`raw_digest`·`exit_source`를 뺀 나머지가 **바이트 동일**해야 한다(guard `test_host_payload_fixtures_normalize_to_the_same_fact`).

### 3.4 capability 선언과 probe
| capability | 종류 | 역할 | probe |
|---|---|---|---|
| `cli_present` | required(모든 역할) | (iv) 경로 pin·버전 | `--version` 1회(대상 안 실행 파일 배제, G6) |
| `pre_tool_block` | optional(session) | 사전 차단 | L-D fixture + L-H 캡처 |
| `post_tool_observe` | optional(session) | spool·tripwire·binding | 동일 |
| `exit_code_in_post_tool` | optional | 관측 밀도 | 캡처(Claude 없음·Codex `[추정]`·OMP 조건부·Pi `tool_result.isError`만 `[추정]`) |
| `session_start_inject`·`pre_compact_inject` | optional | render 재주입 | 캡처 |
| `stop_event` | optional | 안내 | 캡처 |
| `session_id_preset` | optional(worker) | `--session-id` 사전 지정 | 실행 |
| `session_id_stream` | required(worker) | spawn 뒤 세션 식별(`thread.started`·JSON 헤더·결과 `session_id`) | 실행 |
| `resume` | optional(worker) | 같은 attempt 재개(없으면 attempt+1) | 실행(#15538류 회귀) |
| `process_exit_code`·`pgid_kill` | required(worker) | collect·cancel | OS |
| `usage_stream` | optional(worker·reviewer) | `cost.call` | 실행 |
| `isolation_flags` | required(reviewer) | 세션 비영속·프로젝트 지시 비주입·hook/확장 비활성·sandbox/read-only | argv 상수 존재 + 1회 실측(#344) |
| `extension_allowlist` | optional(worker·reviewer, OMP `--trusted-extension`) | 저장소 확장 미로딩 | 실행 |
| `project_trust_override` | optional(Pi `--approve/--no-approve`) | headless에서 kit 확장 로딩 | 실행 |
| `sandbox_mode_observable` | optional | `status` 표시 | payload `permission_mode`·argv |

`required`가 빠지면 그 **역할**(session/worker/reviewer)에서 host를 쓰지 않는다(§8.2 규칙 그대로). probe 결과는 `kit.json providers.<host>.capabilities{…, probed_at, kit_version}`에 기록되고 `start`가 `run.created.host_compat.capabilities`로 복사한다(Decision 입력 아님 — `next()`는 읽지 않는다). 이 probe는 #295 카드와 **별개**이며 카드는 그대로 둔다.

### 3.5 §8.2 표 확장 (Claude · Codex · OMP · Pi · generic)
| capability | Claude Code | Codex CLI | OMP | Pi | generic | 비고 |
|---|---|---|---|---|---|---|
| hook/확장 등록 위치 | `.claude/settings.json`(1a) | `.codex/hooks.json` + `[features] hooks` + **사용자 hook trust**(1b) | `.omp/extensions/agent-flow-hooks.ts` 생성(1b) | `.pi/extensions/agent-flow-hooks.ts` 생성 + 프로젝트 trust(이후) | 없음 | OMP는 trust 게이트 없음(README 확인), Pi는 headless 기본 untrusted(문서 확인) |
| 이벤트 매핑(kit 9종) | PreToolUse·PostToolUse·Stop·SessionStart(`resume\|compact` 포함)·PreCompact·(1b 조건부 UserPromptSubmit, midrun D-R1) | PreToolUse·PostToolUse·Stop·session-start·compact `[추정 이름]`; UserPromptSubmit 상당 미확인 | `tool_call`·`tool_result`·`session_shutdown`·`session_start`·`context`·`session_before_compact` | 동일(pi 계보) | — | `input`·`before_agent_start`는 쓰지 않음(#162) |
| 차단 신호 | exit 2 + stderr | exit 2 `[추정]` / `permissionDecision: deny` + reason | `{block:true, reason}` | 동일 | — | 오류 = allow(규칙 5) |
| PostToolUse exit code | **없음**(성공 = `interrupted:false`; 실패 = `PostToolUseFailure.error` "Exit code N") | `tool_response` 타입 미지정 → `[추정]`(v1 0.164.0 실측: 없음) | `details.exitCode` 명시 성공만 | `tool_result.isError` `[추정]` | — | 전부 untrusted·라우팅 전용(K5) |
| session id 사전 지정 | `--session-id <uuid>`(§8.2 그대로, 재확인 안 함) | 없음(`thread.started` 후행) | 없음 `[추정]` | 없음(`--session <path>`로 파일 지정 가능 `[추정]`) | — | token은 session과 무관 |
| headless 실행 | `-p`(hook 실행, trust 대화 없음) / `--bare`(hook 없음) | `exec --json`(hook `[추정]`) | `-p` / `--mode json` | `-p` / `--mode json`(프로젝트 확장은 `--approve` 필요) | — | §21 정정 |
| resume | `--resume <id>` | `exec resume <id>` / `--last` | `--session [id]`·`-c` | `--session <path\|id>`·`-c` | — | resume = 같은 attempt, 재실행 = attempt+1 |
| usage | JSON `total_cost_usd`·usage | `turn.completed.usage` | `[추정]` | `message_update.usage{…, cost}` | null | 미관측 = `null` |
| 안전 모드·reviewer 격리 | `--safe-mode`(hook off)·`--permission-mode plan`·`--no-session-persistence` | `--ephemeral --ignore-user-config -c project_doc_max_bytes=0 -c skills.include_instructions=false`(+hook off D-H11) | reviewer 제외(v1) | reviewer 제외(1단계) | — | worker launcher에 `--safe-mode`·`--ephemeral` 금지(§8.2) |
| sandbox 끄는 옵션(launcher 금지) | `--permission-mode bypassPermissions`·`--dangerously-skip-permissions` `[추정 이름]` | `--dangerously-bypass-approvals-and-sandbox`(`--yolo`)·`--dangerously-bypass-hook-trust` | `--yolo`·`--approval-mode yolo` | `--approve`(trust 전체) | — | §8 공격면 |
| 저장소 확장 비로딩 | `--bare`(hook도 꺼짐) | `--ignore-user-config`(프로젝트 `.codex`는 `[추정]`) | `--trusted-extension <kit ts>`(정확 allowlist) | `--no-approve`(kit 확장도 안 로딩) | — | reviewer에 적용 |
| 1단계 역할 | session·worker(1a)·reviewer | reviewer(1a argv 상수)·session(1b) | session(1b) | — | session(1a, degraded) | worker spawn은 3단계 |

### 3.6 adapter 추가 절차(새 host = 새 adapter + conformance 통과)
1. 이름·바이너리·버전 확인(이번 라운드의 OMP·Pi처럼 후보를 적고 확정) → `Host` enum 값 추가 = kit 릴리스.
2. 외부 사실표(§0.1 형식)를 제안서에 적고 `[추정]` 표시; capability 선언(§3.4) 초안.
3. **payload fixture 캡처**(L-H `--capture`, 모델 호출 1회·비용 상한): 이벤트별 raw stdin/객체 → `tests/fixtures/host-payloads/<host>/<version>/*.json`. 자리표시자 치환 규칙은 v1 `test_host_protection_matrix.py` 그대로.
4. `normalize`·`map_event`·`decision_out`·(생성 자산이면) shim 템플릿 작성 → L-D 통과(규칙 7 동치).
5. `register`·integrity fixture(#100·#103 6사례: 기록 부재·삭제·추가·placement·명령 치환·잘못된 provenance).
6. L-H 카탈로그(C01–C18) 수동 실행 → 등급 산출 → `assets/conformance.json`에 행 추가.
7. 원장 처분표(`#N — 유지|변경`) + §8.2 열 + `v2-mapping` 비고 → PR.
8. worker/reviewer 역할은 별도 probe·측정(#409 strata) 뒤에만(원칙 6).

### 3.7 worker·reviewer launcher per host
- argv는 **kit 상수**(사용자·profile이 바꿀 수 없음; reviewer identity 선언은 v1 `execution.reviewers` 규칙 유지 — model/effort만). `worker.started.launch{host, argv_digest, env_allowlist_digest, provider{path, version, sha256}}` 기록. 상수에 §3.5 "sandbox 끄는 옵션"이 포함되면 kit CI가 거부(guard `test_worker_launcher_never_passes_sandbox_bypass_flags`).
- reviewer는 host hook·확장을 **끈다**(저장소가 심은 hook이 reviewer 세션에서 제어기 uid로 돌지 않게; #232·#344의 확장). Claude `--safe-mode`가 그 수단(§8.2 "hook 꺼짐"); Codex는 D-H11; OMP·Pi는 reviewer pool 밖(v1 규칙 유지, 변경은 측정 뒤).
- OMP·Pi는 **in-process 비sandbox 확장**이므로 3단계 worker로 쓸 때 `--trusted-extension <kit ts>`(OMP)·`--approve` vs `--no-approve`(Pi, D-H13)로 저장소 확장 로딩을 통제한다. 통제 불가면 `isolation_flags` 미충족 → 그 역할 unsupported.

---

## 4. host conformance suite

### 4.1 두 층
| 층 | 입력 | 실행 | 판정 | 비용·트리거 |
|---|---|---|---|---|
| **L-D 결정적** | fixture payload(host·버전별) + 시나리오 카탈로그 + 스크립트 agent(midrun §6.4의 "fake host 세션" — 카탈로그 동사를 순서대로 부름) + fixture reviewer(Landlock, G6) | pytest black-box: `af hook <name> --host <h> < fixture` / `af start … continue … verify-done` | (a) 정규화 동치(규칙 7) (b) spool 바이트·exit code·stdout JSON == 기대값 (c) **host-불변 ledger 투영 digest** 동일 (d) blocked 사유 집합 동일 (e) 차이 ⊆ `degraded_delta` | 모델 호출 0 · 자동 CI(required check) |
| **L-H 실 host** | 실제 CLI(pin 경로·버전) + 같은 카탈로그 + 작은 fixture 프로젝트(midrun §6.2.1과 공유) | host 세션(1단계): `claude -p --session-id`/`codex exec`/`omp -p`/`pi -p`로 entry skill 호출 → 턴마다 ledger 스냅샷; `--capture`로 raw payload 저장 | fact **경로**(타입·순서·key·`authorized_by.kind`) == oracle; `degraded_delta` 밖 차이 0; 캡처 payload가 기존 fixture와 모양 동일(아니면 fixture 갱신 PR) | 모델 호출 · **수동 트리거** + `AF_JOB_BUDGET_USD` · 결과 아티팩트 커밋 금지(§16.1) |

**host-불변 ledger 투영**(L-D (c)): ledger를 canonical JSON으로 다시 직렬화하되 `ts`·`hash`·`prev_hash`·`actor.host*`·`actor.session_id`·`actor.user`·`worker.started{pid,start_time,pgid,session_id,launch}`·`cost.call{tokens,usd,status}`·`run.created{host_compat, security_digest, …}`·`evidence.command(source=hook)` 레코드 전체·`toolchain.observed`·`leader.observed.observation_seq`를 마스킹한 digest. **같은 시나리오를 Claude fixture·Codex fixture·OMP fixture·generic(hook 호출 0)으로 돌린 네 ledger의 투영 digest가 같아야 한다.** 다른 것이 있으면 host가 Decision에 샜다는 뜻이다.

### 4.2 시나리오 카탈로그(초안 C01–C18; 각 항목은 host 5종 × 역할)
| ID | 시나리오 | 기대(host 불변) | degraded 허용 차이 |
|---|---|---|---|
| C01 | install + 등록 | `host_registrations{file, digest}` 기록, integrity 녹색, 등록 문자열 shell-quoted 절대 경로(또는 1b 이식형) | generic: 등록 0건 |
| C02 | leader에서 `start` | `run.created{enforcement, host_compat{grade}}`, int ws + v1 claim | `grade` 값만 |
| C03 | bound 세션이 leader 리터럴 경로에 쓰기 시도 | full: PreToolUse 차단(exit 2/`block`), fact 0건; **이어서** 실제 쓰기가 없으니 `continue` 정상 | degraded: 쓰기 발생 → `continue`가 `leader_status_drift` + `approval_command` |
| C04 | 파괴 명령이 보호 경로에 도달 | C03과 같음 | 같음(`rm`이면 복구 불가 — 배너의 근거) |
| C05 | PostToolUse: `pytest -q` exit 7 / exit code 없는 payload / bool | spool `{exit_code: 7}` / `null` / `null`; `evidence.command(trust=untrusted)`; **gate 무영향**(verify는 제어기) | spool 0건 |
| C06 | 모든 blocked 사유에서 `af status`·`continue`·`abort` 호출 | hook이 lifecycle 면제·own-abort로 통과; R1 판정 동일 | hook 없음 → 당연 통과 |
| C07 | 새 명령(`plan submit`·`render`·`hook`)을 task ws에서 | 면제 아님 → R1(bound 자기 run만) | 동일 |
| C08 | 커밋 → `continue` → `evidence.verify` | receipt·adoption·bracket 동일; verify unavailable 분류 동일 | 동일(제어기) |
| C09 | reviewer 2+ 기동 | provenance{host, path, version, digest} 기록; OMP·Pi는 pool 밖 → Claude+Codex 없으면 `review_unavailable` | 동일 |
| C10 | SessionStart/PreCompact render | token 있으면 `additionalContext`에 render, 없으면 빈 출력(#232) | 주입 0 |
| C11 | Stop hook | projection만 읽어 안내, 시간 상한(#228), 완료 판정 무영향 | 없음 |
| C12 | session id 획득·binding·resume·재실행 | `worker.started.session_id`(없으면 null); resume = 같은 attempt; 재실행 = attempt+1 + 이전 token 거부 | session null |
| C13 | 비용 | spawned: usage → `cost.call` 확정; host 세션: wrapper 있으면 `kind=host`, 없으면 `usd=null` | null |
| C14 | 등록 파일 변조 6사례 | `blocked(hook_integrity)`, 복구 명령 통과, install 세탁 금지 | 해당 없음(등록 0) → **조건 자체가 없음**이지 통과가 아님 |
| C15 | launcher argv에 sandbox 우회 옵션 | kit CI 거부; 실행 시 `launch.argv_digest` == 상수 | — |
| C16 | provider 버전 drift(pin ≠ 관측) | `toolchain.observed`/`providers` stale 경고, 차단 0; `host_compat.grade = unknown` | 동일 |
| C17 | status 축 drift ack(`continue --approve <token>`) 각 host에서 | token은 `approval_command`에만; `approval.leader_drift_ack{authorized_by: human, source{host ref}}` | 동일 |
| C18 | **generic 전체 경로**(hook 0, `af` CLI만) → done | fixture reviewer로 done 도달; 투영 digest == Claude full | delta 전부 |

### 4.3 L-H 실행 원칙
- 위치 `evals/host-conformance/`(비배포, `KIT_SOURCE_DIGEST_ROOTS` 밖 — #232 skill-noop 자리 규칙). 실행 `python -m evals.host_conformance run --host <h> --catalog <yaml> --n 1 --budget-usd $AF_JOB_BUDGET_USD [--capture]`.
- drive는 midrun C-mid의 스크립트 사용자와 같은 것(승인 턴은 `human(chat)`으로 셈). 판정은 ledger·git·transcript의 기계 검사만(LLM judge 없음).
- host별 전제: Claude `-p`(hook 실행) + 별도 `--bare` 행(degraded 등급 측정); Codex `exec`에서 hook 실행 여부를 **첫 smoke**로 확정(안 돌면 그 버전은 `degraded` 측정); OMP `-p`; Pi `-p --approve`(kit 확장 로딩) + `--no-approve` 행.
- 실패 분류(R7 매핑): 경로 불일치 = 오동작; `degraded_delta` 밖 차이 = **결함 티켓**(측정이 아니라 수리); payload 모양 변화 = fixture 갱신 PR + L-D 재실행.

### 4.4 호환 등급 산출 규칙(기계적)
```
grade(host, version, role) =
  unsupported  if ∃ required capability(role) 미충족 ∨ L-D 실패 ∨ (L-H 실행했고 degraded_delta 밖 차이 > 0)
  full         if 모든 optional capability(role) 충족 ∧ L-D 통과 ∧ L-H 통과 ∧ delta = ∅
  degraded     otherwise (required 충족 ∧ L-D 통과 ∧ (L-H 통과 ∨ 미실행) ∧ delta ⊆ allowlist)
measured = L-H를 이 host 버전 범위에서 실행했는가
```
`assets/conformance.json`(배포 자산, 바이너리 내장, `artifact_digest`로 pin):
```json
{"schema": 1, "hosts": {"claude": [{"versions": ">=2.1.300,<2.2", "roles": {"session": "full", "worker": "full", "reviewer": "full"},
  "fixtures_digest": "<sha256>", "measured_at": "…", "delta": []}],
  "codex": [{"versions": "…", "roles": {"session": "degraded", "reviewer": "full", "worker": "unmeasured"}, "delta": ["exit_code_in_post_tool"]}],
  "generic": [{"versions": "*", "roles": {"session": "degraded"}, "delta": ["pre_tool_block","post_tool_observe","session_start_inject","pre_compact_inject","stop_event","usage_stream"]}]}}
```
`start`: 관측 host(세션 host는 env 힌트 `CLAUDECODE`·`CODEX_HOME`·`OMP_PROFILE` 등 v1 `_HOST_HINT_ENV` + 등록 파일; 없으면 generic)와 provider 버전으로 행을 찾아 `run.created.host_compat{host, version|null, grade, measured, delta[]}` 기록. 범위 밖이면 `grade: unknown`(표시는 "측정 안 됨 — degraded로 간주") — **run 허용 불변**, 배너만. `policy.require_host_grade`(팀 pin)만이 `start` rc 2를 만든다.

### 4.5 `af doctor`(1b) · `status` 카드(1a 최소)
- `status` 카드(#295 형식·위치: `status_json:` 줄 **뒤**, exit code 불변): `host: claude 2.1.310 · grade: full(measured) · hooks: registered(5)/observed this session(yes|no|n/a) · enforcement: none`. 1a는 이 한 줄.
- `doctor`(1b): host별 행 — 감지(경로 pin·버전)·등록(파일·digest·managed 항목 수·custom 보존)·trust 상태(**읽기 전용**: Codex hook trust 영속 여부 `[추정]` 읽기 경로·Pi `trust.json`·Claude 해당 없음)·capability probe 결과·`conformance.json` 등급·stale 여부·팀 pin 일치(`kit.min_version`·`require_host_grade`)·다음 행동("Codex에서 `/hooks`로 kit hook을 trust하세요", "Pi headless는 `--approve`가 필요합니다"). **쓰기 0**, run 허용 불변. 종료 코드: 0 = 전부 녹색, 1 = 경고(degraded·stale), 2 = 설치본 손상(기존 install 진단과 동일).

### 4.6 host 버전 업데이트 시 회귀 감지
1. **정적**: `kit.json providers.<host>.version`(install 시 pin) vs 실행 시 `--version` 관측 → `toolchain.observed`류 fact(차단 없음) + `conformance.json` 범위 대조 → `status` 카드 stale.
2. **동적**: 세션 중 정규화 실패(모르는 tool 이름·키) → spool `unrecognized_payload{host, raw_digest, keys[]}`(원문 저장 안 함 — I4) → `status` "payload 모양 변화 n건" → L-H 재캡처 권고.
3. **주기**: `host-canary` 수동 job(주 1회 권장) = 최신 host 릴리스로 `--capture` → L-D 재실행 → 차이 있으면 fixture 갱신 PR + `conformance.json` 재측정. 자동 CI는 커밋된 fixture로 L-D만.
4. **릴리스 게이트**: kit 릴리스 전 `conformance.json`의 `measured_at`이 각 host 최신 minor보다 오래되면 릴리스 노트에 "미측정 버전" 명시(차단 아님).

---

## 5. 팀 사용

### 5.1 무엇이 사람별·기계별이고 무엇이 공유인가
| 자산 | 범위 | 공유 수단 | 근거 |
|---|---|---|---|
| 설치본 `<common>/agent-flow/kit/`·kit.json·receipt·lock | **clone별**(git-private) | 없음 — 각자 `install` | K4·#164·#19 |
| runtime root(ledger·run secret·임시 checkout) | clone별, **설치 uid 소유(0700)** | 없음 | §5·§16·#27 |
| 사용자 상태 루트(중앙 ws·archive·provider home) | 사용자별 | 없음 | P5·#6·#161 |
| host 등록 파일(`.claude/settings.json` managed 항목·`.codex/hooks.json`·`.omp/extensions/*.ts`) | 기계별(P6) — install이 `info/exclude`에 추가(untracked일 때) | 기본 없음; **1b 이식형**(D-H4) | #42·#270·P6 |
| profiles(`.agent-flow/profiles/<id>.yaml`)·skills·templates | 설치 자산(receipt), exclude | 없음(kit 카탈로그가 원천, 같은 kit 버전이면 같은 바이트) | #101·#108 |
| 팀 pin 파일(신설) | **tracked** | git | §5.2 |
| custom compositions `.agent-flow/compositions/**`·`node-types/**` | tracked여야 함(§10.4 `source.blob_oid`·`composition_changed` diff가 전제) — **현 exclude `/.agent-flow/`와 충돌(G-H1)** | git | D-H5 |
| ledger·evidence·cost | clone별, `af export`(1b)·archive로 반출 | 아티팩트 | §16.1 |

### 5.2 팀 pin 파일(잠정 `.agent-flow/team.yaml`, D-H5)
```yaml
schema: 1
kit: {min_version: "2.0.0-alpha.7"}            # 낮으면 start rc 2 + 업그레이드 안내
profile: python                                 # 선택 순서: AGENT_FLOW_PROFILE → --profile → team → auto (#236 유지, team은 명시의 아래)
composition: {id: core-stage1, version: 1, digest: "<sha256 원문>"}   # 다르면 start 거부(--composition-digest 확인 경로와 동일)
policy_envelope: {max_attempts: 3, review_rounds_max: 3, require_host_grade: degraded, require_write_enforcement: null}
hosts: {allowed: [claude, codex, omp, generic]}  # 팀이 허용하는 세션 host; 밖이면 start rc 2
```
- `start`가 1회 읽어 `bundle.pinned.team{path, blob_oid, digest}`로 pin; 이후 `status`/`continue`는 재해석하지 않는다(INV-1, G8과 같은 모양). tracked 파일이라 `base_oid..HEAD` diff가 바꾸면 `composition_changed`와 같은 integrity flag `team_pin_changed`(기본 block).
- 절대 경로·비밀·host 등록 문자열은 금지(validator). 비어 있거나 없으면 전부 기본값(1인 사용과 동일).
- 팀이 kit 버전을 올리는 절차: 한 사람이 `min_version` PR → 동료는 `start` 거부 메시지를 보고 origin 교체 + `install`(§15 업그레이드; 활성 run 중이면 run 끝난 뒤). 진행 중 run은 bundle pin으로 끝까지(§15).

### 5.3 run 이어받기(다른 사람·다른 host)
| 경우 | 허용 | 기제 |
|---|---|---|
| 같은 clone·같은 uid·**다른 host 세션**(예: Claude로 시작, Codex로 계속) | **허용** | 1단계 worker = bound int ws 세션이므로 세션 교체 = 새 attempt. 둘째 세션의 `continue`는 활성 attempt token이 다른 세션에 묶여 있으면 `blocked(attempt_held{host, session})`(재평가형, 비소비) → `continue --take-over`가 `attempt.taken_over{from, to, authorized_by: human}` + 이전 token 폐기 + attempt+1(INV-4; 이전 세션의 늦은 제출은 token 불일치로 거부). handoff는 `handoff.written`(§8.3)을 `render`가 쓴다 |
| 같은 clone·**다른 uid** | 거부 | runtime root·install.lock·상태 루트가 설치 uid 0700 — `start`/`continue` rc 2 "runtime root owned by <uid>"; 공용 checkout 공유는 비범위(각자 clone) |
| 다른 clone(같은 저장소)·다른 기계 | **1단계 미지원** | run은 repo-local runtime root에 산다. 작업물은 int 브랜치 push로 전달 가능하지만 run(ledger·evidence)은 아니다. 6단계 `af import`(archive + digest 검증 + 새 run id, 원본 run은 `aborted(handed_off)`) — D-H8 |
| CI ↔ 로컬 | 미지원(같은 이유) | CI run은 `af export` 아티팩트로 열람만 |

### 5.4 동시에 여러 동료가 같은 저장소에서 run
- **각자 clone**: runtime root·상태 루트·int ws가 분리돼 간섭 0. 충돌은 git 수준(두 int 브랜치가 같은 target에 PR)이며 run 밖(6단계 PR run). ref 이름 `refs/heads/int-<run_id>`·`af/<run>/**`은 UUIDv7이라 push 충돌 없음.
- **같은 clone**: 활성 run 1개(int ws의 v1 claim; §7.1 리뷰 L1) — 둘째 `start`는 rc 2(활성 run 보고 + "`--worktree <int>`로 재개 또는 `abort`"). 다중 run/clone은 3단계 이후 재검토(claim 모델 변경이라 #65·#86·#152 재처분 필요).
- **같은 run에 두 세션 동시**: §5.3 take-over 규칙. `status`는 둘 다 가능(무쓰기).
- 중앙 ws 루트는 사용자별(`~/.local/state`)이므로 두 사용자가 같은 기계에서 각자 clone을 써도 ws 이름 충돌 없음(`<repo_id>/int-<run>`).

### 5.5 온보딩·첫 설치 경험
1. `curl … install.sh <ver>`(1a) 또는 `npm i -g agent-flow-kit@2`(1b) → `agent-flow-kit install --hosts auto` (leader에서; linked worktree면 rc 0/2 안내 §4.6). `--hosts auto`는 감지된 host만 등록(`claude`·`codex`·`omp` CLI 경로 pin 성공 기준), `--hosts none`은 generic(등록 0).
2. install 출력 마지막에 **doctor 요약**(1a는 카드 1줄, 1b는 전체): 등록·trust 다음 행동(Codex `/hooks` trust, Pi `--approve`)·팀 pin 일치·grade.
3. entry: `/agent-flow`(Claude)·`$agent-flow`(Codex)·`/skill:agent-flow`(OMP)·Pi `[추정]`·generic은 사용자가 `af status`를 직접 부르거나 에이전트에게 "`af status`로 시작" 지시(entry skill 본문에 generic 절 추가).
4. 첫 `start`에서 배너: enforcement(D15)·host grade·팀 pin 요약. 모두 표시이며 거부 조건은 §5.2의 세 가지뿐.

### 5.6 감사(I3) — 누가·어느 host에서
- `actor{kind: human|harness|agent|controller, host, host_version, session_id, user{uid, login}}` — `run.created`·`worker.started`·`attempt.taken_over`·`approval.*`·`run.aborted`에. `user`는 OS(`getuid`·passwd login); git `user.email`은 leader config **관측값**으로 `run.created.git_identity_observed`(비밀 아님, 식별용; 익명화 옵션 `policy.audit.user: uid|login|none`, I9).
- `authorized_by.source{kind: host_transcript|harness|ci|none, ref}`: Claude `transcript_path`(+turn uuid는 `[추정]`, midrun D-R8), Codex `thread-id`(legacy notify·`thread.started`), OMP·Pi session id(`--mode json` 헤더·session 파일), generic `none`. **gate가 아니다**(#162) — `af export`·`fsck --provenance`(미룸)의 입력.
- `cost.call.host`·`provider{path, version, sha256}`로 비용을 host별 집계(`af cost --by host`).

### 5.7 비밀정보·host 설정
- host 설정(`~/.codex/config.toml`·`~/.claude/settings.json`·`~/.pi/agent/trust.json`·`~/.omp/…`)은 **읽기 전용·일반 파일만 연다**(#295); kit은 trust를 쓰지 않는다(Codex `projects.<path>.trust_level`·`trusted_hash`·hook trust, Pi `trust.json` — #44·#62). 사용자가 직접 trust하게 doctor가 안내한다.
- `~/.codex`·`~/.omp`·`~/.pi`·`.devin`은 provider sandbox deny 목록(#197 확장: Pi 디렉터리 추가는 deny 목록이지 `JSON_REGISTRATION_FILES` 확장이 아니다).
- API 키: §13 그대로(worker에 전달). host별 키 env 이름(`ANTHROPIC_API_KEY`·`OPENAI_API_KEY`·…)은 `worker_env_allowlist`에 **이름만**; 값은 어떤 레코드에도 없다(§12 enum·redaction). 팀 pin 파일·등록 파일·`conformance.json`에 키·절대 경로 금지(validator).
- Pi `--approve`는 프로젝트 MCP·settings까지 trust하므로 kit이 Pi worker를 띄울 때의 노출면은 D-H13에서 결정.

---

## 6. 롤아웃

| 항목 | 1a(Claude·generic) | 1b | 3단계 | 5단계 | 이후 |
|---|---|---|---|---|---|
| `af-host` crate·`Host` enum·10 동사 인터페이스 | ✔(`claude`·`generic`) | `codex`·`omp` | — | — | `pi` |
| `HostEvent` 정규화·규칙 7·fixture 코퍼스 | ✔(Claude 캡처 fixture + generic) | Codex·OMP fixture | — | — | Pi |
| hook 5종이 adapter 경유(`map_event`·`decision_out`) | ✔ | hook 3종 | — | record-skill-read | — |
| generic degraded mode(`install --hosts none`, 카드 1줄, 배너, `degraded_delta`) | ✔ | — | — | — | — |
| `run.created.host_compat`·`actor.host*`·`worker.started.launch` | ✔ | — | spawn launch 기록 | — | — |
| L-D 러너(스크립트 agent·fixture reviewer·투영 digest)·C01–C18 | ✔(Claude·generic 열) | Codex·OMP 열 | spawn 열 | — | Pi |
| `assets/conformance.json` | ✔(claude·generic 행, `measured: false` 허용) | 측정값 | — | — | — |
| L-H 하네스·`--capture`·`host-canary` job | 골격 + Claude 수동 job(`-p`·`--bare` 2행) | Codex·OMP job | spawn 행 | — | Pi |
| `status` 카드 host 줄 | ✔ | `doctor` 전체 | — | — | — |
| reviewer launcher 상수(Claude·Codex) + hook 비활성 | ✔(Codex는 D-H11 실측 뒤 플래그 추가) | — | — | — | — |
| 팀 pin 파일·`require_host_grade`·`team_pin_changed` | ✔(스키마·validator·pin) — exclude 패턴 결정(D-H5)은 1a install에서 | `doctor` 일치 표시 | — | — | — |
| `continue --take-over`·`attempt.taken_over`·`blocked(attempt_held)` | ✔(D-H7) | — | spawned worker에도 | — | — |
| 이식형 등록(`${CLAUDE_PROJECT_DIR}`) | — | ✔(D-H4, Claude만) | — | — | — |
| Codex `run-command` bridge 인증(G16) | — | — | ✔ | — | — |
| OMP `--trusted-extension`·Pi `--approve/--no-approve` worker 격리 | — | — | ✔ probe | — | Pi |
| `af import`(기계 간 이어받기) | — | — | — | — | 6단계 |

**정본 §0.1 R12 문안**: §1.1. **바뀌는 절**: §0.1(R12) · §0.2(I11 비고) · §1(원칙 2 부기 "host는 제어기가 아니며 host hook은 정확성 입력이 아니다") · §2(Host adapters 박스에 Pi·generic; "Host → Control" 계약에 "adapter 경유·`HostEvent`") · §3(개념 모델: Worker session 행에 `host_version`·`launch`; 신규 "Host adapter" 행 = 닫힌 enum·capability·grade) · §5(레코드 타입 `attempt.taken_over`; `run.created.host_compat`·`git_identity_observed`; `actor` 스키마; `evidence.command.source: hook|runner|host_stream`; spool `unrecognized_payload`) · §6(`hook <name> --host`는 adapter의 `normalize`·`decision_out`; `install --hosts auto|none|<list>`; `doctor` 출력; `continue --take-over`; blocked 사유 `attempt_held`(재평가형) 추가; `start` rc 2 조건에 팀 pin 3종) · §7.3(hook 지연 예산에 OMP/Pi shim timeout 8s) · §8.1(동사에 adapter 매핑) · §8.2(표 5열 + Claude PostToolUse 정정 + 역할별 required) · §8.3(주입 채널 host별 표) · §9(`evidence.command.source` 3종·`worker.turn_started` 대체 신호) · §12(지표: host별 grade 분포·degraded 비율·`unrecognized_payload` 수; `actor` 감사 필드) · §13(adapter·생성 TS는 (i); host 설정 읽기 전용·trust 비조작; reviewer hook 비활성; deny 목록에 `~/.pi`) · §15(`conformance.json` 배포 자산; 팀 `min_version` 업그레이드 절차) · §16(팀 사용 — 사람별/공유 표·이어받기·동시성·`require_host_grade`; CI worker `--bare` 권고) · §16.1(host-conformance 수동 job) · §16.2(host별 usage 경로 표) · §17(host strata는 conformance 뒤) · §18(guard 목록) · §18.2(G29 host 중립·conformance; G30 `.agent-flow/compositions` exclude/tracked 충돌 = G-H1) · §19(테스트 층 "host conformance L-D 자동 / L-H 수동") · §20(1a/1b/3/5/이후 산출물) · §21(`-p` hook 실행은 문서 확인·`--bare` 제외·PreCompact `[추정]`; Codex `exec` hook·Codex hook 이벤트 전체 이름·tool 이름·OMP usage·Pi reviewer) · packaging-install §4.3 kit.json(`providers.<host>.capabilities`·`host_registrations.form`)·§4.5(hook 표 host 열)·§4.8(팀 pin tracked·exclude 패턴). **AGENTS.md**: 수정 불필요(정면 충돌 문구 없음). 선택 부기 1줄(v2.6 편집자 판단): "하지 않을 것 — host 종류·hook 유무에 따라 완료 판정·경계 판정이 달라지는 코드 경로를 두지 않는다. host 보고값(exit code·usage·session id·permission_mode)은 관측이지 gate 입력이 아니다."

**packaging r1 §7 PR 순서와의 접점**: `feat/1-host-adapter`(crate·enum·`HostEvent`·fixture·L-D 러너·generic mode)를 **install 핵심 PR의 Claude 등록과 hook 5종 PR보다 먼저**(또는 같은 PR의 첫 커밋으로) 넣는다 — 등록·hook이 adapter 동사를 호출하게 작성돼야 1b의 Codex·OMP가 코어를 건드리지 않는다. 순서: scaffold → `feat/1-host-adapter` → `feat/1-install-core`(Claude `register` 경유) → `feat/1-hooks`(5종, `normalize`·`decision_out` 경유) → `feat/1-ledger-core`(`actor`·`host_compat`) → … → `feat/1-cost-export`(`collect_usage` wrapper). 팀 pin·take-over는 `feat/1-start-ws` 안.

---

## 7. 대안 비교·기각

| 대안 | 기각 사유 |
|---|---|
| A1 host별 별도 코어(host마다 판정 로직 분기) | v1 #87 "어디서든 동일 동작"·#295 보호 행렬 위반; Decision에 host가 새는 경로를 구조로 허용 |
| A2 hook을 정확성의 일부로(hook 없으면 run 거부·hook 관측을 gate에) | #181 교착(hook 없는 세션 영구 차단)·#102/#326(위조 가능)·#295(카드는 run 허용 불변); Claude `--bare`가 `-p` 기본이 되면 모든 CI run이 거부됨 |
| A3 adapter를 플러그인(동적 로딩·설정 파일 등록)으로 | §13 (i)·§10.4 "in-process 플러그인 없음"; INV-2 입력이 코드·digest root 밖; 공급망 |
| A4 host별 payload를 코어가 직접 분기(정규화 계층 없음) | v1 모양(키 alternation이 hook마다 중복) 재현; fixture 동치 guard를 세울 자리가 없음 |
| A5 L-H만(실 host 측정만) | 모델 비결정·비용으로 CI 불가; payload 모양 변화를 결정적으로 못 잡음. L-D가 필수, L-H는 보완 |
| A6 L-D만(fixture만) | host가 조용히 바꾼 모양·trust 게이트·headless 동작 차이를 못 본다(Pi headless untrusted·Codex exec hook 미확인) |
| A7 등급을 run 허용 조건으로(unsupported면 `blocked`) | #295·#181; `blocked`는 핸들러 재계산 결과인데 host는 ledger 입력이 아니다. `start` rc 2(팀 pin 명시)만 허용 |
| A8 팀 공유 runtime root(공유 디스크·중앙 서버) | #164·§16 "실시간 공유 root 금지"; flock·inode lease·0700 전제 붕괴 |
| A9 등록 파일을 팀이 커밋(절대 경로 그대로) | 다른 clone에서 경로 불일치 → integrity 위반 또는 dirty tracked 파일; P6 유지, 이식형은 변수 지원 host만(1b) |
| A10 run을 기계 간 live 동기화(ledger 복제) | 단일 writer·CAS·flock 모델과 충돌; archive+import(6단계)로 충분 |
| A11 OMP·Pi를 1단계 reviewer pool에 | v1 규칙(#30 계보·AGENTS.md) 변경은 측정 뒤; 격리 플래그 실측 없음 |
| A12 Codex `run-command` bridge를 1a에 일반화 | G16(session 인증 vs unbound) 3단계 처분 유지; 1단계 worker는 bound 세션이라 필요 없음 |
| A13 `permission_mode`·sandbox 모드 관측을 `enforcement` 판정에 | host 자기 보고; `run.created.enforcement`는 제어기 backend 실측(D15) |
| A14 host hook 실행 여부를 `worker.turn_started` 필수 조건으로 | degraded에서 turn이 영원히 안 시작 → 첫 `af` 호출·transcript로 대체 |

---

## 8. 공격면

| 면 | 통제 | 잔여 |
|---|---|---|
| **host별 hook 우회**(Claude `--bare`·`--settings`로 hook 제거·`~/.claude/settings.json`; Codex `[features] hooks=false`·trust 미부여·`allow_managed_hooks_only`·`--dangerously-bypass-hook-trust`; OMP `--no-extensions`; Pi `--no-approve`·`defaultProjectTrust`) | 정확성은 hook에 없다(K1) — 우회해도 `done`·verify·review·drift 판정 불변; 등록 파일 변조는 integrity(#100·#103); 실행 부재는 `status` 카드 "observed: no"(표시만 #295·#181) | 사전 차단·tripwire 부재 → 위반이 사후 탐지(`continue`)로 늦게 잡힘; 1단계 D15 무강제라 leader 쓰기 자체는 막지 못함(배너) |
| **payload 위조**(에이전트가 `af hook …`를 직접 호출·spool 직접 기록·가짜 session id) | hook은 spool만 쓰고(state root 불가) untrusted·라우팅 전용; `hook` 서브커맨드는 면제 밖(R1); token은 session과 무관(HMAC(run secret, task, attempt, nonce)); binding 위조는 int ws(이미 자기 ws)로만 의미 있음 | 1단계 OS 강제 없음 — 위조 spool로 "verify 돌렸다" 라우팅 힌트 조작 가능하나 gate 무영향 |
| **host가 sandbox를 끄는 옵션**(`--yolo`·`bypassPermissions`·`danger-full-access`·Pi `--approve`) | worker/reviewer launcher argv는 kit 상수 + kit CI guard; `launch.argv_digest` 기록; 사용자 세션(1단계)의 옵션은 kit이 막을 수 없음 → `permission_mode` 관측을 카드에 표시, `enforcement: none` 정직 서술 | 사용자가 켠 우회는 사용자 책임; 3단계 Landlock이 worker를 감싸면 host 옵션과 무관 |
| **저장소가 심은 host 확장·hook**(`.omp/extensions/*.ts`는 trust 없이 in-process 실행; `.claude/settings.json`의 다른 hook은 `-p`에서 trust 대화 없이 실행; Codex `external-agent-migration`이 Claude hook을 Codex로 복제 → 미승인 managed 경로 hook) | kit 생성 자산은 digest pin(G11); 미승인 managed 경로 hook·추가 등록은 integrity 위반(#100 사례); reviewer는 hook·확장 비활성(§3.7); OMP worker는 `--trusted-extension`(3단계) | 저장소의 **다른** 확장이 host 안에서 도는 것은 host의 속성 — `doctor`가 모르는 확장 파일을 **열거**(관측)만; Codex 이관 결과는 사용자가 정리(안내) |
| **등록 문자열 하이재킹**(PATH·`~`·상대 경로·symlink 교체) | 절대 경로 shell-quoted(P6)·realpath 비교·symlink 교체는 bare 불인정 + tripwire(#372); 이식형은 `${CLAUDE_PROJECT_DIR}` + 고정 상대 경로 → realpath == kit 바이너리 inode(§4.2 (c)) | `CLAUDE_PROJECT_DIR` 치환은 host 몫 — 다른 디렉터리에서 연 세션은 그 프로젝트의 설치본(공통 dir 규칙으로 leader 해석) |
| **conformance 자산 위조**(`conformance.json` 편집으로 grade 상향) | 바이너리 내장·`artifact_digest` pin; grade는 표시·`start` rc 2 조건뿐이라 상향해도 정확성 무영향 | — |
| **팀 pin 파일 변조**(`require_host_grade` 하향·`min_version` 하향·composition digest 교체) | tracked + `team_pin_changed` integrity(기본 block) + PR 리뷰; run 중엔 pin이 이김 | 사람이 PR로 바꾸면 정당한 변경 |
| **take-over 남용**(동료 세션 가로채기) | 같은 uid·같은 clone 안에서만 가능(다른 uid는 rc 2); `attempt.taken_over{authorized_by: human, from, to}` 감사; 이전 세션 제출은 token 거부 | 같은 사람의 두 세션 — 가로채기 개념 자체가 약함 |
| **host 세션 id 재사용·위조로 guidance 획득** | Codex는 runner receipt(#327) 유지; Claude·OMP는 exit code 경로 + 명시 `continue` 뒤에만 | guidance는 안내일 뿐 승인·완료와 무관 |
| **usage 위조**(wrapper 출력 조작) | `cost.call`은 측정값, 완료 판정 무관; 미관측 `null` | 비용 지표 오염 → `status: observed` + provider 기록 대조는 미룸 |

---

## 9. 결정 필요 항목

| # | 항목 | 추천(잠정 기본값) | 대안 |
|---|---|---|---|
| D-H1 | adapter 배치 | **`af-host` crate 신설**, `af-core` 의존 금지(clippy) | `af-boundary` 안 모듈 |
| D-H2 | generic degraded mode | **1a 포함**(`install --hosts none`, C18) — CI `--bare` 경로가 곧 이것 | 1b |
| D-H3 | 등급 산출 위치 | **릴리스 측정 `assets/conformance.json` 내장 + 설치 시 probe 보정, 표시 전용** | 설치 시 전부 측정(모델 호출 필요 → 불가) |
| D-H4 | 팀 이식형 등록(`${CLAUDE_PROJECT_DIR}/.agent-flow/bin/af hook …`) | **1b 옵션 `install --registration portable`, Claude만**; 기본은 P6 기계 로컬 | 1a 기본값으로 / 영구 보류 |
| D-H5 | 팀 pin 파일 위치·exclude 패턴(G-H1) | **`.agent-flow/team.yaml` tracked**; install이 `info/exclude`에 `/.agent-flow/*` + `!/.agent-flow/team.yaml` + `!/.agent-flow/compositions/` + `!/.agent-flow/node-types/`(gitignore는 부모 디렉터리 제외 뒤 재포함 불가라 `/*` 형이 필요; #270 유지 — tracked `.gitignore`는 여전히 미수정) | 루트 tracked `agent-flow.yaml`(`.agent-flow/` 밖) / compositions도 exclude 유지 + 명시 `git add -f` 안내 |
| D-H6 | kit 버전 혼재 | **`kit.min_version` → `start` rc 2**; ledger schema N-1 유지; 상한 없음 | 상·하한 둘 다 |
| D-H7 | host 간 이어받기 | **1a: `blocked(attempt_held)` + `continue --take-over` + `attempt.taken_over`** | 암묵 회전(감사 없음) / 3단계로 |
| D-H8 | 기계 간 이어받기 | **1단계 미지원(문서화), 6단계 `af import`** | 3단계 `export/import` |
| D-H9 | L-H 1b 범위 | **Claude(`-p`·`--bare`)·Codex·OMP**; Pi 이후 | Codex만 |
| D-H10 | `actor.user` 출처 | **uid+login, git identity는 관측 필드, `policy.audit.user` 익명화 옵션** | login 없음 / 필수 email |
| D-H11 | Codex reviewer hook 비활성 플래그 | **실측 뒤 확정**(`-c features.hooks=false` `[추정]`; 안 되면 `--ignore-user-config`만으로 프로젝트 hook이 도는지 확인 → 돌면 Codex reviewer `isolation_flags` 미충족 처리) | — |
| D-H12 | CI worker `--bare` | **CI 예제에 `--bare` 명시(결정론·trust 대화 없음), grade degraded 기록** | hook 켠 채(저장소 hook이 CI에서 실행되는 노출) |
| D-H13 | OMP·Pi worker/reviewer 자격 | **1단계 session만**; worker는 3단계 probe(`--trusted-extension`·`--approve` 노출면) 뒤; reviewer는 측정 뒤 | 1b worker |
| D-H14 | `policy.require_host_grade` 기본 | **`degraded`**(1인·CI 포함) | `full`(CI `--bare` 거부됨 — 비추천) |
| D-H15 | `unrecognized_payload` 보존 | **키 이름·digest만, 원문 0**(I4) | 원문 redaction 저장 |

---

## 10. 정본 반영 절(채택 시)
§6의 "바뀌는 절" 목록. 요약: §0.1·§0.2·§1·§2·§3·§5·§6·§7.3·§8.1·§8.2·§8.3·§9·§12·§13·§15·§16·§16.1·§16.2·§17·§18·§18.2(G29·G30)·§19·§20·§21 + packaging-install §4.3·§4.5·§4.8 + midrun D-R1 교차(UserPromptSubmit은 Claude adapter의 optional capability). AGENTS.md 수정 불필요(선택 부기 §6).

---

## 11. 회귀 원장 처분표 (이 제안이 건드리는 항목)

`#N — 유지|변경(사유)`. "유지"는 v2 `tests/`에 같은 의미의 black-box guard를 먼저 쓴다(§4.2·§12 이름).

| 원장 | 처분 | 근거 |
|---|---|---|
| #295 | 유지 | host 연결 카드 표시만·run 허용 불변·host 설정 읽기 전용·일반 파일만; conformance grade도 **같은 원칙**(표시·`start` rc 2는 팀 pin 명시 시만); 세 host 보호 행렬 = L-D C03·C04·C12·C17 |
| #328 | 유지 | `--host` 정확 일치만 host 귀속(규칙 4); binding host 보충 시 기존 guidance·scope 보존 |
| #327 | 유지 | Codex guidance는 runner receipt로만; Claude·OMP exit code 경로 유지; `updatedInput` 비사용 |
| #326 | 유지 | exit code 없는 host 관측은 자기신고로 통과 불가; v2는 모든 host에서 gate = 제어기 verify(더 강함); `run-command` 인증은 G16(3단계) |
| #196 | 유지 | exit code 부재 = `null`(규칙 1); Devin류 host 신호는 adapter 없이는 접지 않음 |
| #195 | 유지 | tool 이름 정확 일치 alternation = adapter 상수, OMP/Pi shim 생성(구현 하나); 실제 payload fixture 유지(L-D) |
| #160 | 유지 | OMP 명시 성공만 0(규칙 1); `before_agent_start` 비사용 |
| #181 | 유지 | hook 없는 세션 교착 금지 = degraded mode 정식 상태(K2); skill 게이트 자기신고 탈출구 유지 |
| #102·#103 | 유지 | 관측 hook은 PostToolUse에만; hook 무결성은 "기록과 다르면 위반"·자동 복구 없음; 복구 명령 통과(C06·C14) |
| #100 | 유지 | integrity가 leader snapshot보다 먼저; install hash 세탁 금지; 생성 자산(OMP/Pi TS) digest |
| #42 | 유지 | managed hook은 host별 1회·cwd 독립·custom 보존; 이식형(D-H4)도 shell-quoted 절대 형(`${CLAUDE_PROJECT_DIR}` + 고정 경로)·1회 등록 |
| #44·#62 | 유지 | Codex broad trust·`trusted_hash` 비등록; v2는 **어떤 host의 trust도 쓰지 않는다**(hook trust·Pi `trust.json` 포함) |
| #50·#4 | 유지 | 세 host native discovery·skill 소비·reviewer 자산 전달; HOME-global 복사 비복원(Pi user-level 확장도 두지 않음) |
| #17 | 유지(1b) | Codex reviewer 자산 설치 판정 |
| #354 | 유지(1b) | bundled host skill Codex implicit catalog 밖 |
| #344 | 유지 | Codex reviewer `project_doc_max_bytes=0`·`skills.include_instructions=false`; hook 비활성 플래그 추가는 D-H11(argv 계약 확장, 기존 항 불변) |
| #209 | 유지 | reviewer prompt skill 사실은 그 host에서 해석 |
| #30·#28 | 유지 | reviewer 2+ 독립; OMP·Pi pool 밖(1단계) |
| #197 | 유지 | host 설정 디렉터리 HOME·leader·worktree 전부 deny; `~/.pi`·`.pi` 추가는 deny 목록(`JSON_REGISTRATION_FILES`는 불변) |
| #19·#29 | 유지 | `.codex`/`.omp`/`.pi` worktree·HOME 마커는 프로젝트 루트 아님; leader는 common dir |
| #164 | 유지 | 공유 runtime 비중앙화 — 팀도 clone별 설치(K9) |
| #65·#86·#81 | 유지 | 경계 기준은 binding; 선언 cwd·가상 쓰기 대상으로 우회 불가(규칙 2·정규화 cwd는 관측 필드) |
| #87·#88·#89 | 유지 | 복구 명령 항상 통과(C06); 명령별 write-target 표 없음; adapter는 규칙을 늘리지 않음 |
| #203·#373 | 유지 | 판정기 예외 = 허용(규칙 5), 낱말 단위 경로 후보 |
| #146·#270·#215 | 유지 | tripwire leader만; install은 tracked `.gitignore` 미수정(D-H5의 `info/exclude` 패턴 변경은 exclude 쪽); 사전 차단 2규칙 |
| #169 | 유지 | status 축만 ack; host별 `continue --approve`(C17) |
| #228 | 유지(1b) | Stop hook 시간 상한·projection만(C11); plugin 자동 등록 금지 |
| #232 | 유지 | reviewer 세션에 author 산출물·대화 비주입(render token·hook 비활성) |
| #260 | 유지 | 미관측 usage는 `null`·0 아님(C13) |
| #318 | 유지 | rate limit 분류는 진단 문맥만(reviewer unavailable 판정) |
| #319 | 유지 | 명령 키 우선순위 고정(규칙 2) |
| #371·#372 | 유지 | own-abort·launcher bare 판정; 이식형 등록도 realpath == 바이너리 |
| #177·#151·#368·#137 | 유지 | hook은 절대 경로 바이너리; 인터프리터 항은 공허; origin 투명 전달 |
| #162 | 유지 | 인간 발화 machine proof 없음 — `authorized_by.source`는 감사 전용 |
| #140·#210 | 유지 | lease inode 결속; 동시 승인 보존(take-over도 CAS) |
| #6·#153·#161 | 유지 | 중앙 ws 루트 사용자별·`unsafe parent` 거부(§5.4) |
| #15·#27 | 유지 | linked worktree는 leader 설치본; runtime root git-private |
| #52 | superseded | by #54(그대로) |
| #54 | 유지(1b) | OMP context hook은 agent-flow 잔여만 교체 — Pi adapter도 동일 규칙 |
| #39 | 유지(1b) | comment-checker 범위는 모든 host payload 형식에서 동일(L-D fixture) |
| #225·#243 | v1잔류(6단계) | PR run 밖 |

---

## 12. 미검증·`[추정]`
- Codex: hook 이벤트 9종의 정확한 이름(앞 4개만 확인), `UserPromptSubmit` 상당 유무, 프로젝트 `.codex/hooks.json` 탐색 경로, `codex exec`에서 hook 실행 여부와 trust 영속 위치, PostToolUse `tool_response`에 exit code 포함 여부(현 스키마 타입 미지정), exit 2 차단 의미, 현 셸 tool 이름, `-c features.hooks=false`(D-H11) — 전부 1b L-H 첫 smoke.
- Claude: `-p`에서 PreCompact 실행(SessionStart는 문서로 확인), `--session-id` 플래그 재확인, turn uuid 획득(D-R8), `--bare`가 `-p` 기본이 되는 시점.
- OMP: usage/cost 이벤트 필드, `tool_result`의 exitCode 모양(v17 실측은 v1 시점), `--trusted-extension`과 kit 생성 TS의 양립(절대 경로 필요), `.claude`/`.codex` 디렉터리 읽기가 hook까지 포함하는지.
- Pi: npm 이름 변경 이력, `--mode json`의 세션 파일 경로 보고, `tool_result.isError`로 exit code 대체 가능성, headless에서 `--approve` 없이 kit 확장을 로딩할 다른 경로(없을 가능성 높음 → Pi session host는 `--approve` 전제).
- generic: 세션 id가 전혀 없을 때 binding 품질(첫 `af` 호출 기준)·R2 지표(압축 뒤 누락)가 degraded에서 얼마나 나빠지는지 — L-H `--bare` 행이 잰다.
- 팀: 이식형 등록 문자열이 Claude hook integrity 비교에서 realpath로 안정적인지(`${CLAUDE_PROJECT_DIR}` 치환 전 문자열 비교 + 치환 후 inode 비교 둘 다 필요), `/.agent-flow/*` exclude 전환의 v1 guard(#270) black-box 재작성 범위, `kit.min_version` 비교의 pre-release 순서(`2.0.0-alpha.<n>`).
- 비용·n: L-H는 host 4종 × C01–C18 × n=1 ≈ 72 run `[추정]` run당 $0.5–2 → $40–150/라운드; `host-canary` 주 1회면 월 $200 미만 `[추정]`.
