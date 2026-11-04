# 에이전트 하네스의 스킬 전달 방식 조사 — agentFlow v2 시사점

작성: 2026-11-03. 읽기 전용 조사(저장소 수정 0, `references/` 실행·import 0).
표기: `[소스]` = 소스 코드 직접 확인, `[문서]` = 공식 문서, `[관측]` = 이 저장소의 실측 기록, `[추정]` = 추론, `[미확인]` = 확인 못 함.

## 0. 조사 범위와 접근 한계

| 대상 | 확인한 원천 (커밋·URL) |
|---|---|
| agentFlow v1 | `references/v1@b421c977/` (skills/, hooks/, workflows/, tests/, regression-ledger/) |
| agentFlow v2 | 이 저장소 작업 트리: 설계 `docs/design/agent-flow-v2-design.md`, `crates/*`, `evals/skills/results/*` |
| moru-core | `github.com/taehwandev/moru-core` @ `335f005d` (2026-11-03). 이전 분석은 `ce3dd56c` 기준(`docs/reviews/moru-core-*.md`, 설계 §22) |
| oh-my-pi (OMP) | `github.com/can1357/oh-my-pi` @ `594670d6` (2026-11-03) |
| pi | `github.com/badlogic/pi-mono` @ `f4098474` (2026-11-03) |
| pstack | `github.com/cursor/plugins` @ `ae5650fe` (2026-10-31), `pstack/` v0.15.36 |
| Claude Code | https://code.claude.com/docs/en/skills , https://code.claude.com/docs/en/hooks (2026-11-03 조회) |
| OpenAI Codex CLI | `github.com/openai/codex` @ `61635845` (2026-11-03) 소스. 공식 문서 developers.openai.com은 **이 세션 네트워크에서 접근 불가**(DNS 차단) — 소스로 대체 |
| OpenHands | `github.com/OpenHands/software-agent-sdk` @ `77e7ce75` (2026-11-03) |
| Aider | `github.com/Aider-AI/aider` @ `5dc9490b` (main) |
| opencode | `github.com/sst/opencode` @ `6d1c444b` (2026-11-03) — 일부만 |
| ThinkRail | 기존 조사 `docs/references/thinkrail-7c9150c.md`만(재확인 안 함) |
| Cursor rules | **cursor.com 접근 불가**(DNS 차단). 조사 제외 `[미확인]` |
| GitHub issue `chonamdoo/agentFlow#100` §5 | GitHub MCP `issue_read`로 읽음 — 아래에서 검증 |

---

## 1. agentFlow v1 (`chonamdoo/agent-flow@b421c977`)

**본문이 들어오는 시점**: 두 갈래가 섞여 있다.
- (a) phase prompt가 SKILL.md **경로를 적고 "읽어라"라고 지시**한다. 예: `workflows/full-feature.yaml:13-31`의 `domain-grill` phase는 `skills.required: [grill-with-docs, grilling, domain-modeling]`를 선언하고, prompt에 "Run `.agent-flow/skills/grill-with-docs/SKILL.md` exactly as written"이라고 쓴다. `red` phase(`:250-289`)도 같다. 본문은 에이전트가 도구로 읽어야 context에 들어온다(on demand, 지시에 의한 읽기).
- (b) 선택된 "local contract"(규범 문서)는 envelope에 **본문을 인라인**하고, 일반 routed skill은 **경로 + digest 읽기 계획**만 싣는다. 근거는 guard `tests/test_t6_context.py:173-193`이다. 이 guard는 author와 reviewer prompt마다 contract 본문이 정확히 1회 있고, 일반 skill은 `required_read_paths`로만 나타나는지 확인한다. 같은 파일 `:429-450`은 bundled 스킬을 "body 1" 별칭과 sha256으로 한 번만 싣는지 확인한다. reviewer prompt에는 선택된 reference 본문을 넣는다(`tests/test_architecture_skill_contract.py:210-221`).

**선택 주체**: 제어기(runner)가 결정한다. phase 선언 `skills.required`, profile 라우팅 표(selector·어휘·`task_terms`), 계획 파일 경로로 고른다(원장 `skills-prompt` #135·#148·#182·#220·#273, `regression-ledger/ledger.md:213-233`). 설명을 보고 모델이 고르는 방식이 아니다. 단, `.agent-flow/local-skills/<name>/`은 **배치만으로 활성**된다(#109, `ledger.md:215`). 스킬 77개 중 `disable-model-invocation: true`는 4개다: `agent-flow`, `agent-flow-diagnosing-bugs`, `grill-with-docs`, `to-prd`(`grep` 전수). 나머지는 host가 설명을 보고 implicit으로 읽을 수도 있다. Codex의 `.agents/skills`에 대해서는 정책 파일로 implicit 여부를 다룬다(`tests/test_custom_skill_install.py:182-204`).

**압축·재개 뒤**: 제어기 차원의 재주입은 없다. 다음 phase의 prompt가 다시 경로를 지시할 뿐이다. `hooks/record-skill-read.py:20-23`의 주석은 Claude 문서를 인용한다. Claude Code는 Skill tool로 넣은 본문을 "does not re-read the skill file on later turns" 한다는 것이다.

**크기 상한**: external required 스킬에는 바이트 예산이 있다. profile이 선언한 스킬은 예산에서 뺀다(#166, `ledger.md:224`). android Clean implement 노드 하나에 라우팅되는 8개 SKILL.md는 합계 72,734 B다(`docs/design/proposals/skill-sources.md:46`).

**사용 증거**: `hooks/record-skill-read.py`가 PostToolUse에서 SKILL.md 읽기, `Skill` tool 호출, `skill://` 읽기, 셸 `cat` 같은 읽기를 관측한다. 결과는 `.agent-flow/skills-read.jsonl`에 append한다(`:1-10`, `:66-109`). 이 hook은 차단하지 않는다. completion gate는 marker `skill-use-evidence: verified|unavailable`를 요구한다. hook이 없는 세션에서는 `unavailable` 자기신고로 통과한다(`tests/test_skill_use_evidence.py:204-312`, 특히 `:297` `test_hookless_session_passes_by_reporting_unavailable`). 즉 **읽기 관측 + 자기신고 marker**의 이중 구조다. 효과 측정은 `tools/skill-noop/` A/B harness가 맡는다(v1 `AGENTS.md:18`, #232·#247·#251). v2 설계는 "#181 롤백 원인"을 이렇게 진단했다. 로드 검증을 host 관측에 의존한 층이 결함이었다는 것이다(`proposals/skill-sources.md:49`).

---

## 2. agentFlow v2 (이 저장소)

### 2.1 계약 (설계)

- **선택**: 제어기가 결정적으로 붙인다. attach는 `team.yaml.attach` → `skills.local.yaml.attach` → staging → detach → `requires_skills` 폐쇄 순으로 해석한다(설계 `:554`, `crates/af-cli/src/skillset.rs:1-30`). 배치는 등록만 하고 attach하지 않는다(`skillset.rs:6-8`). v1 #109를 바꾼 지점이다. 진입 스킬 `agent-flow`는 `disable-model-invocation: true`라서 사용자가 명시적으로 호출할 때만 쓰인다(`assets/skills/agent-flow/SKILL.md:4`, 설계 `:554`).
- **본문 시점**: 제어기가 `render(ledger, invocation)`의 안정 prefix P3에 attach된 SKILL.md와 manifest `inject` 파일의 **전 바이트**를 넣는다. 구분자는 `<<<skill name sha256 bytes>>>`다(설계 `:356`, `crates/af-core/src/render.rs:1-24`, `:1017-1040`). 이 포함 사실은 INV-2에 따른 순수 함수 성질이고 guard로 고정한다. 모델에 실제로 닿는지는 **채널 등급**으로 따로 표시한다(설계 `:357`):
  - (A) 제어기가 argv를 소유하는 경로: `--append-system-prompt-file` = `guaranteed`(3단계 worker, 1단계 reviewer)
  - (B) host hook: Claude SessionStart·PostToolUse `additionalContext` = `hook`
  - (C) `continue` stdout 2 KiB 요약 + render 파일 경로 = `offered`
- **압축·재개**: 1b `session-render`가 SessionStart `compact|resume`에서, 같은 session_id가 live owner binding일 때만 **원본 전체**를 재주입한다(설계 `:358`, §33.2(3) `:2416`, `crates/af-cli/src/hook.rs:877-884`, `crates/af-host/src/caps.rs:331`의 `reinject_on: ["compact","resume"]`). PreCompact는 `additionalContext`가 없어서 관측 전용으로 쓴다. 이 점은 공식 문서로 재확인했다(§7.1). 1a에는 재주입이 없고 `retention: unknown`을 표시한다. "한 번 전달함"은 영구 면제가 아니다(§33.2(5)).
- **크기**: 스킬별 32 KiB는 오류, 노드별 128 KiB는 경고다(`skillset.rs:46-47`, 설계 `:554`, 둘 다 `[추정]` 기본값). `policy.render.max_tokens` 8,000을 넘으면 절단하지 않고 `blocked(render_overflow)`, 또는 `start` 단계의 V27로 거부한다(설계 `:356`). Claude hook 채널은 **10,000 B 실측 상한**이다(`caps.rs:329`). 이를 넘으면 af가 직접 축약형을 만든다(`hook.rs:1149-1200` `bounded_render`). 순서는 `full` → `reasons_elided` → `suffix`(가변 suffix + `<<<af render-pointer …>>>`) → `pointer`다. 이때 스킬 본문은 파일 포인터로만 간다(설계 §33.13 `:2545-2546`). Codex의 `max_bytes`는 미측정(`None`), generic `stdout_path`는 2,048 B다(`caps.rs:383-407`).
- **증거**: 단계를 분리한다(설계 §33.1 `:2394-2408`). 출처·선택 → 렌더(`render.emitted`의 `prefix_digest`·`skills[]`) → 채널 제출(`render.submitted{channel, scope: full|suffix|pointer, sha256}`) → 요청 포함 관측(host conformance) → 행동 효과(외부 oracle). 이 중 어느 것도 완료 증거가 아니고 `next()` 입력도 아니다. 자기신고 marker는 쓰지 않는다(AGENTS.md).
- **host 사본**: `af skill apply`가 `.claude/skills`, `.agents/skills`, `.omp/skills`에 **프롬프트 전용 파생 사본**을 둔다. frontmatter는 `name`, `description`, 명시 호출 플래그(항상 true), `user-invocable`만 남기고, `hooks`·`allowed-tools`·`!`cmd``는 제거한다. Codex는 `allow_implicit_invocation: false` 정책을 쓴다(`crates/af-install/src/skill_export.rs:1-36`, `:48-120`). 목적은 사용자 명시 호출만 허용하고 모델 자동 로드로 중복 주입되는 것을 막는 것이다.
- **prompt-context**(UserPromptSubmit 매 턴 상태 주입): H2가 미판정이라 **기본 미등록**이고 opt-in이며, 1,024 B 상한에 `next_command`는 넣지 않는다(설계 `:2337-2343`).

### 2.2 실측 (이 저장소)

- Claude Code 2.1.312: `additionalContext`가 9,990 B이면 모델이 끝의 nonce를 인용했다. 10,010 B 이상이면 `<persisted-output>` 미리보기로 바뀌었다(설계 `:2545`). 공식 문서의 "10,000 characters, … file path and a preview of up to the first 2,000 characters"(§7.1)와 일치한다. 문서 단위는 문자이고 af 상수 단위는 바이트다. 한국어 같은 멀티바이트 본문에서는 af 상수가 더 보수적이다 `[추정]`.
- `-p` 모드에서도 managed hook이 발화하고, `--resume`·`/compact`는 SessionStart `resume`·`compact`를 발화했다. `session-render`가 두 경우 모두 재주입했다(`:2543-2544`).
- **C-skill Stage P**(`evals/skills/results/stage-p-2026-10-29/README.md`, 130 run, n=1/셀, 주장용 아님): 규칙 준수율 on/native/off는 S1에서 100/100/34%, S2(긴 스킬 + inject)에서 100/97.5/68%, S3(compact ×2)에서 97/97/58%였다. `on − native` = −2.5%p, CI [−14.8, +9.3]로 `inconclusive`다. on의 토큰/성공 비율은 native의 2.1–4.4배다.
- **Stage C 탐색**(`stage-c-2026-10-29/README.md`, 120 run): 규칙을 전부 지킨 run은 on 37/40, native 38/40, off 0/40이었다. 저자 해석은 "스킬 효과는 크고, on과 native는 같다"이다. false complete는 on 2, native 4, off 2였다.
- 여기서 `native` arm은 agentFlow 없이 같은 바이트를 `.claude/skills/`에 둔 경우, 즉 host의 설명 기반 자동 로드다(설계 `:671`).

### 2.3 코드-설계 불일치 (issue #100 §4 재확인)

- kit 로더는 kit manifest에서 `inject`·`requires_skills`만 읽고 `status`(candidate)를 검사하지 않는다(`skillset.rs:519-521`의 주석과 코드). issue #100의 지적이 맞다.

---

## 3. moru-core (`taehwandev/moru-core@335f005d`)

- **본문 시점·선택**: 1단계는 setup이 각 runtime의 user-level 지시 파일(CLAUDE.md·AGENTS.md·Gemini)에 "bridge block"을 넣는 것이다. 이 블록은 런타임에게 프로젝트 루트 지시 파일을 열고, 요청을 route하고, route의 `required_docs`를 읽고, 확인할 수 없으면 멈추라고 지시한다(`docs/skills/agent-runtime-integration/references/runtime-hook-install.md:236-244`). 프로젝트 `AGENTS.md`는 "Read `common/skills/agent-operating-skill/SKILL.md` before project work"(`AGENTS.md:37`)라고 하고, launcher `start --command <route>`가 manifest를 낸다. 에이전트는 "Use the manifest; stop on `missing`. Read `required_docs` and explicit dependencies, references on demand"를 따른다(`AGENTS.md:46-58`). 즉 **결정적 라우팅이 만든 "읽을 목록" + 에이전트의 도구 읽기**다. 본문을 주입하지 않는다.
- **증거**: "record `source docs` with its takeaway only when listed"(`AGENTS.md:56-57`)는 자기신고다. 이전 분석(`docs/reviews/moru-core-knowledge-opus55.md:26-27`)은 스킬 카드 anatomy(`use_when/skip_when/stop_if/verification`)와 skill learning 파이프라인(`agent_skill_maintenance.py`)이 "측정 단계 없음"이라 불채택이라고 판정했다. 현 HEAD의 `scripts/agent_skill_hooks.py:1`도 "Closeout adapters for retrospective skill-document maintenance"로, 사후 스킬 문서 갱신이지 전달 관측이 아니다.
- **압축·재개**: continuation checkpoint와 `resume` hook(`scripts/agent_hook_resume.py:1-13`)으로 run 소유권과 작업 상태를 복원한다. 스킬 본문을 재주입하는 경로는 찾지 못했다 `[미확인]`.
- **크기**: 노드 frontmatter 120줄 초과 검사(이전 분석 `:26`, `workflow_doc_node_rules.py:27`). 전달 바이트 상한은 `[미확인]`.
- **ce3dd56c 이후 변화**: 위 구조(bridge block → AGENTS.md → route manifest `required_docs`)는 설계 §22의 평가와 같은 방향이다. 새로 확인한 것은 Codex·Claude native agent 역할 파일 설치(`runtime-hook-install.md:18-30`, `:113-120`)다. 이것은 스킬 전달이 아니라 subagent 역할 정의다.

---

## 4. oh-my-pi (OMP, `can1357/oh-my-pi@594670d6`)

- **본문 시점**: 시스템 프롬프트에는 이름과 설명만 넣는다. 본문은 `read skill://<name>`으로 on-demand 로드한다(`docs/skills.md:3-7`). 읽기 도구(`readsSkillUris`)가 없으면 목록 자체를 뺀다(`:139-149`). 목록이 시스템 프롬프트에서 빠진 경우를 위한 별도 notice 템플릿이 있다. "When a task matches one of them, you MUST read `skill://<name>` before proceeding"(`packages/coding-agent/src/prompts/system/skillful-notice.md`). 사용자가 `/skill:<name>`을 쓰면 frontmatter를 떼고 본문을 "[IMPORTANT: User invoked …] Full skill below" 형태의 custom message로 주입한다(`docs/skills.md:155-176`, `prompts/skills/user-invocation.md`). subagent frontmatter `autoloadSkills`는 본문을 **결정적으로 자동 주입**한다(`autoload.md`, `docs/skills.md:176`). "Task tool subagents … there is no per-task skill pinning override"(`:153`).
- **선택**: 모델이 설명을 보고 고른다. 사용자는 `/skill:`로, subagent 정의는 `autoloadSkills`로 지정한다. `hide`/`disableModelInvocation`은 목록에서 숨길 뿐 로드는 가능하다(`:151`). `globs`·`alwaysApply`는 "metadata here, not automatic skill-invocation controls"다(`:63`).
- **압축**: tool-result prune에서 "Never prune `skill` tool results, `read` results of `skill://` paths, or reads of the active plan reference file"(`docs/compaction.md:249`). prune은 보호하지만, 요약형 compaction의 cut point 이전 메시지에서 skill 본문이 살아남는지는 확인하지 못했다 `[미확인]`. 재주입 경로는 찾지 못했다.
- **크기**: 설명은 백그라운드 fast model로 압축할 수 있다(`extensibility/skill-descriptions.ts:27-31`: `MAX_COMPRESSED_CHARS = 160`, 12단어). auto-learn managed skill 본문은 64,000 B 상한이다(`autolearn/managed-skills.ts:20`). 일반 스킬 본문 상한은 "only local skill files read whole"(`docs/skills.md:224`), 즉 절단 없음이다.
- **증거**: 별도 사용 텔레메트리는 `[미확인]`. `read skill://` 도구 호출이 transcript에 남는다. v1 hook이 이를 관측했다(`record-skill-read.py:93-95`).
- **auto-learn**(experimental): 모델이 스킬을 생성·개선해 `~/.omp/agent/managed-skills`에 쓴다. 우선순위는 최하위다(`docs/skills.md:81`, `:102`). agentFlow AGENTS.md "자동 승격 금지"의 반대 사례다.
- 캐시 구조(이전 조사 `proposals/skill-sources.md:45`): block 0(템플릿·skills·rules) → 마지막 `<project-context>` 가변 block. `--append-system-prompt`는 footer 끝에 붙는다.

## 5. pi (`badlogic/pi-mono@f4098474`)

- **본문 시점**: "At startup, Pi scans configured skill locations and adds each skill's name, description, and path to the system prompt. It does not add the full instructions."(`packages/coding-agent/docs/skills.md:43`). 구현은 `<available_skills>` XML이고, "Use the read tool to load a skill's file when the task matches its description"라고 적혀 있다. `disableModelInvocation` 스킬은 목록에서 제외한다(`src/core/skills.ts:358-388`).
- **선택**: 모델이 설명을 보고 고른다. 원문 경고 "A model might fail to load a relevant skill, so use `/skill:name` when you need to force it."(`docs/skills.md:45`, issue #100이 인용한 `:43-45` 범위와 일치). `/skill:name`은 본문을 `<skill name location>` 블록으로 감싸 user 메시지에 확장한다(`src/core/agent-session.ts:2232-2246`).
- **압축**: 스킬을 특별히 다루지 않는다. 일반 compaction이 최근 `keepRecentTokens: 20000`을 남기고 나머지를 요약한다(`src/core/compaction/compaction.ts:123-129`, `:431-472`). 시스템 프롬프트의 목록은 남는다. cut 이전에 읽은 skill 본문은 요약에 흡수된다 `[소스 기반 추정]`. 재주입은 없다.
- **크기**: 이름 ≤ 64자, 설명 ≤ 1,024자(`docs/skills.md:81`). 본문 상한은 문서에 없다.
- **증거**: 없음. read 도구 호출과 `skill_expansion` 오류 이벤트(`agent-session.ts:2250-2251`)뿐이다.

## 6. pstack (`cursor/plugins` → `pstack` v0.15.36 @ `ae5650fe`)

- **검증**: 스킬 58개 중 57개가 `disable-model-invocation: true`이고 예외는 `setup-pstack` 하나다. `grep -L` 전수로 확인했고 **issue #100 §5와 일치**한다.
- **선택**: 사용자가 `/poteto-mode`를 명시 호출한다(`skills/poteto-mode/SKILL.md:1-6`, 이 스킬도 disable-model-invocation). 그러면 본문의 **고정 트리거 표**를 모델이 해석한다. 예: "Code crossing a function boundary → the **architect** skill"(`:23`), "Any prose surface … → the **unslop** skill"(`:27`). 모델은 `../<name>/SKILL.md`를 직접 읽는다(`:11`). 표는 고정이지만 매칭은 모델 판단이다(키워드 엔진 없음) `[소스]`.
- **subagent 전달**: `agents/poteto-agent.md`는 "Read the `poteto-mode` skill's `SKILL.md` in full before doing any work … Your skill catalog hides this skill"라고 지시하고, 부모가 절대 경로를 넘긴다(`poteto-mode/SKILL.md:11`). 지시에 의한 읽기다.
- **압축·재개**: 장기 실행은 `/loop` tick마다 "Re-read the execution playbook from trunk"(`playbooks/multi-phase-plan.md:35`, `:42`, `playbooks/autopilot-full.md:22`)로 **주기적 재읽기 지시**에 의존한다. compaction 직전에는 `pause-safely` playbook이 resume note를 파일로 쓴다(`playbooks/pause-safely.md:8`). 제어기 재주입은 없다.
- **크기**: `poteto-mode/SKILL.md` 21,670 B, 58개 합계 223,086 B(`wc -c`). Claude Code의 압축 재부착 상한 5,000 토큰/스킬(§7.1)을 넘을 수 있는 크기다 `[추정]`.
- **증거**: "Cite only principles whose leaf SKILL.md you read this session"(`:15`)라는 **자기 인용 규약**이다. 기계 관측은 없다.

---

## 7. 그 밖의 주요 하네스

### 7.1 Claude Code Agent Skills (공식 문서, 2026-11-03)
출처: https://code.claude.com/docs/en/skills , https://code.claude.com/docs/en/hooks

- **본문 시점**: "skill descriptions are loaded into context … full skill content only loads when invoked". 호출되면 "the rendered `SKILL.md` content enters the conversation as a single message and stays there across later turns", "does not re-read the skill file on later turns".
- **선택**: 기본은 사용자 `/name`과 모델 자동 선택 둘 다 가능하다. `disable-model-invocation: true`면 모델은 호출할 수 없고 **설명도 context에 넣지 않으며** subagent preload도 막는다. `user-invocable: false`면 모델 전용이다. `paths` glob이 있으면 해당 파일 작업 때만 자동 로드한다. `context: fork`는 subagent에서 실행한다. skill `hooks`는 호출 시점부터 세션 끝까지 등록된다.
- **압축**: "re-attaches the most recent invocation of each skill after the summary, keeping the first 5,000 tokens of each … combined budget of 25,000 tokens … starting from the most recently invoked skill, so older skills can be dropped entirely". troubleshooting은 "invoke the skill again", "put the most important instructions near the top", "Claude skipped a rule that must hold every time: move the rule into a hook"을 권한다. hook이 넣은 context는 압축 때 요약된다(이전 조사 `proposals/skill-sources.md:40`).
- **크기**: 목록 예산은 context window의 1%다(`skillListingBudgetFraction`, `SLASH_COMMAND_TOOL_CHAR_BUDGET`). 넘치면 덜 쓰인 스킬의 설명부터 뺀다(이름은 유지). 설명 + `when_to_use`는 1,536자에서 자른다. SKILL.md는 500줄 미만을 권장한다. hook `additionalContext`, `systemMessage`, stdout은 **각 10,000 characters**이고, 넘으면 파일로 저장하고 앞 2,000자 미리보기만 보인다("Claude can read the file, but Claude Code doesn't ask it to").
- **SessionStart**: matcher는 `startup|resume|clear|compact|fork`이고 `additionalContext`를 지원한다. "at the start of the conversation, before the first prompt"에 놓이며 `reloadSkills` 필드도 있다. PreCompact는 `decision`·exit 2만 쓴다.
- **증거**: `/skill-doctor`(v2.1.252+)는 스킬별 비용과 호출 빈도를 보이고 "flags skills … never been invoked". `claude plugin eval`은 `tool_used: Skill` grader로 트리거율을 잰다. skill-creator의 with/without benchmark도 있다. 모두 **호출 사실** 측정이고 준수 측정은 eval 사용자 몫이다.

### 7.2 OpenAI Codex CLI (`openai/codex@61635845` 소스)

- **본문 시점**: 카탈로그(name, description, path)를 developer role의 `skills.catalog` fragment로 넣는다(`codex-rs/ext/skills/src/fragments.rs:42-70`). 지시문은 "If the user names a skill (with `$SkillName` or plain text) OR the task clearly matches a skill's description … you must use that skill for that turn … **Do not carry skills across turns unless re-mentioned**", "the main agent must read its `SKILL.md` completely before taking task actions … Do not delegate reading … to a subagent"(`catalog_prompt.rs:7-23`, `:24-40`)이다. 사용자가 `$skill`로 명시 호출하면 **해당 턴의 user fragment** `<skill>`로 본문을 하네스가 주입한다(`fragments.rs:72-127`, `extension.rs:380`, `:440-475`).
- **선택**: 모델이 설명을 보고 고르거나(implicit) 사용자가 `$name`으로 고른다(explicit). `agents/openai.yaml`의 `policy.allow_implicit_invocation: false`면 "not injected into the model context by default, but can still be invoked explicitly"(`codex-rs/skills/src/assets/samples/skill-creator/references/openai_yaml.md:47-49`, 기본 true). 실험 코드로 BM25·n-gram·LRU 등 **결정적 저비용 selector**를 "shadow mode on every turn"으로 돌려 모델 선택과 비교하지만, 모델이 보는 카탈로그는 바꾸지 않는다(`dynamic_skill_selector.rs:44-58`, `config.rs:38-39`).
- **압축**: config 주석 "skill additions and edits share a cumulative metadata budget until compaction"(`config.rs:8`)으로 보아 카탈로그는 compaction 뒤 다시 렌더된다 `[추정]`. explicit 본문이 compaction 뒤 재주입되는지는 `[미확인]`. "Do not carry skills across turns" 규칙상 턴마다 재언급이 필요하다.
- **크기**: 카탈로그 예산은 context window의 2%이고, window를 모르면 8,000자, 설정 상한은 10,000 토큰, 설명은 1,024자다(`render.rs:23-27`, `:169-194`). **explicit 주입 본문은 8,000 B에서 절단하고** "exceeded the main prompt context limit and was truncated" 경고를 낸다(`render.rs:25`, `:1206-1208`, `extension.rs:448-456`). AGENTS.md는 `project_doc_max_bytes` 기본 32 KiB다(`codex-rs/config/src/config_toml.rs:77`).
- **증거**: OTel 이벤트 `codex.skill_invocation{skill.name, invocation_type: explicit|implicit}`(`codex-rs/otel/src/skill_invocation.rs:1-2`: "an invocation does not imply successful task completion"), implicit 호출 기록(`extension.rs:315-322`), 카탈로그 entry 수 metric(`catalog_observability.rs`). 지시문은 "Announce which skill(s) you're using"이라는 자기신고도 요구한다.

### 7.3 OpenHands (`OpenHands/software-agent-sdk@77e7ce75`)

- **본문 시점과 선택**: 세 종류다(`openhands-sdk/openhands/sdk/context/agent_context.py:335-358`, `:360-400`).
  - trigger 없는 legacy repo skill: **system message suffix의 `<REPO_CONTEXT>`에 항상 전문**.
  - AgentSkills(SKILL.md): `<available_skills>` 목록(progressive disclosure). 모델이 `invoke_skill` 도구로 부른다(`tool/builtins/invoke_skill.py`).
  - trigger 스킬: 사용자 메시지에 키워드가 매칭되면 하네스가 user message suffix에 `<EXTRA_INFO>`로 **자동 주입**한다("based on a keyword match … It may or may not be relevant", `prompts/templates/skill_knowledge_info.j2`, `agent_context.py:517-570`). `PathTrigger`는 파일을 건드릴 때 주입한다(`skills/trigger.py:39-48`, `agent_context.py:577-590`).
- **압축**: 대화당 1회만 주입한다. `activated_knowledge_skills`·`activated_path_rules`가 dedup한다(`conversation/state.py:134-146`, "dedup rule injection once per conversation"). condenser가 요약한 뒤 재주입하는지는 `[미확인]`. dedup 목록이 유지되므로 재주입하지 않는다고 본다 `[추정]`. REPO_CONTEXT는 system 층이라 남는다.
- **증거**: `invoked_skills`·`activated_knowledge_skills` 상태 필드(`state.py:148-154`)와 로그 "Skill '%s' triggered by keyword"(`agent_context.py:547-551`).

### 7.4 Aider (`Aider-AI/aider@5dc9490b`)

- "skill" 개념은 없다. `CONVENTIONS.md`를 `/read`나 `--read`로 read-only 추가하면 "cached if prompt caching is enabled"이고, `.aider.conf.yml read:`로 항상 로드한다(`aider/website/docs/usage/conventions.md`). 사용자나 설정이 결정적으로 고른다.
- 매 요청마다 `format_chat_chunks`가 `get_readonly_files_messages()`로 **파일 전문을 다시 넣는다**(`aider/coders/base_coder.py:763-777`, `:1282`). 요약 대상은 `done_messages`(대화 이력)뿐이라 규칙은 압축되지 않는다 `[소스]`. 사용 증거는 없다.

### 7.5 opencode (`sst/opencode@6d1c444b`, 부분)

- 카탈로그 `<available_skills>`에 "Use the skill tool to load a skill when a task matches its description"이라고 적고, 사용자가 직접 호출하면 같은 `<skill_content>` 블록이 들어간다(`packages/core/src/skill/instructions.ts:15-33`). 카탈로그 변경은 delta 메시지로 알린다(`:35-46`). skill tool은 permission ruleset으로 걸러낸다(`instructions.ts:48-50`, `tool/plugin/skill.ts:37-55`). 압축과 크기는 `[미확인]`.

### 7.6 ThinkRail (`JetBrains/thinkrail@7c9150c`, 기존 조사만)

- 이식형 스킬을 제자리 읽기(pi가 파서)하고 trust 게이트 `load|untrusted|pending-ack|disabled`를 둔다. "trust 뒤에만 system prompt로"(`docs/references/thinkrail-7c9150c.md:166-170`). "live 목록 매 프롬프트 주입은 시도 후 철회 — the tools + skill carry it instead"(`:120`). compaction은 pi에 위임하고 host는 재시도하지 않는다(`:121`).

### 7.7 Cursor rules·Cline·goose
- Cursor 문서(cursor.com)는 이 세션에서 DNS가 차단되어 확인하지 못했다 `[미확인]`. Cline·goose는 시간 관계로 조사하지 않았다 `[미확인]`.

---

## 8. 비교표

| 시스템 | 본문 진입 시점 | 선택 주체 | 압축·재개 뒤 | 크기 상한·절단 | 사용 증거 |
|---|---|---|---|---|---|
| agentFlow v1 | phase prompt가 경로 지시 → 에이전트 읽기. contract는 envelope 인라인 | 제어기(phase 선언·profile 라우팅), local-skills는 배치=활성 | 제어기 재주입 없음(다음 phase가 재지시) | external required 바이트 예산(#166) | 읽기 hook 로그 + `skill-use-evidence` 자기신고 marker(hookless는 `unavailable` 통과), skill-noop A/B |
| agentFlow v2 | 제어기 `render` prefix P3에 전 바이트. 채널 등급 guaranteed/hook/offered | 제어기 attach(team/local 선언, 결정적). 진입 스킬만 사용자 명시 | 1b SessionStart `compact\|resume`에서 원본 전체 재주입(owner binding만). 1a는 `retention: unknown` | 32 KiB/스킬 오류, 128 KiB/노드 경고, 8,000 토큰 초과 시 block(절단 없음). Claude hook 10,000 B 넘으면 suffix + 포인터 | `render.emitted`/`render.submitted{scope}` fact(완료 증거 아님), C-skill 사전등록 A/B |
| moru-core | bridge block → AGENTS.md → route manifest `required_docs`를 에이전트가 읽음 | 결정적 route + 에이전트 읽기 | resume hook은 run 상태 복원, 스킬 재주입 `[미확인]` | 노드 120줄 검사 | `source docs` takeaway 자기신고 |
| OMP | 이름·설명은 system, 본문은 `read skill://`. `/skill:`·`autoloadSkills`는 메시지 주입 | 모델(설명), 사용자, subagent 정의 | skill 결과는 prune 제외. 요약 생존·재주입 `[미확인]` | 일반 본문 무절단, 설명 압축 160자, managed 64 KB | transcript의 read 호출뿐 |
| pi | 이름·설명·경로는 system, 본문은 read | 모델(설명), `/skill:name` | 특별 처리 없음(최근 20k 토큰 외 요약) | 설명 1,024자 | 없음 |
| pstack | `/poteto-mode` 본문의 고정 트리거 표 → 모델이 leaf SKILL.md를 읽음 | 사용자 진입 + 표 기반 모델 판단(57/58 명시 전용) | tick마다 재읽기 지시, pause-safely note | 진입 스킬 21.7 KB | "읽은 것만 인용" 자기 규약 |
| Claude Code | 설명은 시작 시, 본문은 호출 시 1회(재읽기 없음) | 모델(설명)·사용자 `/name`·`paths` | 스킬별 최근 호출을 앞 5,000 토큰, 합계 25,000까지 재부착(오래된 것부터 탈락). hook context는 요약 | 목록 1% 예산, 설명 1,536자, hook 10,000자 넘으면 파일 + 2,000자 미리보기 | `/skill-doctor` 호출 빈도, `plugin eval` `tool_used: Skill` |
| Codex CLI | 카탈로그는 developer msg. explicit 본문은 해당 턴 user fragment. implicit은 모델이 읽음 | 모델·`$name`·`allow_implicit_invocation`. shadow 결정적 selector(관측만) | 카탈로그 재렌더 `[추정]`, "Do not carry skills across turns" | 카탈로그 2%/8,000자, explicit 본문 **8,000 B 절단 + 경고** | OTel `codex.skill_invocation{explicit\|implicit}` |
| OpenHands | repo skill은 system 상시 전문. AgentSkills는 목록 + `invoke_skill`. trigger는 user suffix 자동 주입 | 키워드·경로 trigger(결정적), 모델, 상시 | trigger·rule은 대화당 1회 dedup, 재주입 `[미확인/추정 없음]` | `[미확인]` | `invoked_skills`·`activated_*` 상태, 로그 |
| Aider | read-only 파일 전문을 **매 요청** 재전송 | 사용자·설정 | 파일은 요약 대상 아님(항상 원문) | 없음(모델 창) | 없음 |
| ThinkRail | trust 뒤 system prompt, 제자리 읽기 | 모델 + trust 게이트 | pi 위임 | 도구 출력 50 KiB | trust 상태 |

---

## 9. issue #100 §5 검증 결과

| #100 §5 주장 | 검증 |
|---|---|
| omp: 시스템 프롬프트엔 이름·설명, 본문은 `skill://` read | **맞음** (`docs/skills.md:3-7`). 보충: `/skill:`·subagent `autoloadSkills`는 본문을 결정적으로 메시지 주입. 시스템 프롬프트에서 목록을 빼는 경우의 "MUST read" notice가 있음 |
| pi: 같은 방식, "A model might fail to load a relevant skill" `:43-45` | **맞음** (현 HEAD에서도 `:43-45`) |
| Claude Code: 같은 방식, 본문은 쓸 때만 | **맞음**. 보충: 압축 뒤 5k/25k 토큰 재부착, `disable-model-invocation`이면 설명도 context에서 빠짐 |
| pstack: 58 중 57 `disable-model-invocation: true`, 예외 `setup-pstack`, `/poteto-mode` 고정 라우팅 표 | **맞음** (`@ae5650fe` 전수). 보충: 표 해석은 모델 판단이고, 자기 인용 규약과 tick 재읽기에 의존 |
| "host 사본이 현재 코드에서 어디까지 구현됐는지 미확인" | **구현돼 있음**: `crates/af-install/src/skill_export.rs`(파생 정규화, 명시 호출 플래그 강제, Codex 정책 `allow_implicit_invocation: false`, receipt·exclude). 설계 §32.x `feat/1b-skill-apply` |

---

## 10. 가장 중요한 발견 3가지

1. **업계 표준은 "설명은 상시, 본문은 모델이 고를 때"이며, 모든 1차 문서가 미로드 위험을 인정한다.** 근거는 pi `skills.md:45`, Claude troubleshooting "Skill not triggering", Codex "must read … completely"다. 결정적 보장 쪽에는 세 부류가 있다. (i) 제어기·하네스가 본문을 넣는다: v2 render, Codex `$name` explicit, OMP `autoloadSkills`, OpenHands trigger·REPO_CONTEXT, Aider `read:`. (ii) 사용자가 명시 호출한다. (iii) 고정 표를 보고 모델이 읽는다(pstack, moru). 압축 뒤 **원본을 재주입하는 것은 v2(1b)와 Claude Code(부분 재부착)뿐**이다. Claude도 앞 5,000 토큰, 합계 25,000 토큰 상한이 있고 오래된 스킬은 탈락한다. 나머지는 재주입이 없거나 확인하지 못했다.
2. **host 주입 채널에는 거의 다 작은 바이트 상한이 있다.** Claude hook은 10,000자(af 실측 10,000 B)이고, 넘으면 미리보기로 바뀌어 모델이 보지 못한다. Codex explicit 본문은 8,000 B에서 **조용히 절단**한다(경고만). generic stdout은 2 KiB다. v2의 "절단하지 않고 block 또는 정직한 포인터" 정책은 다른 하네스에 없는 강점이다. 반대로 v1 Android 노드처럼 72 KB 규모 스킬은 1단계 host 세션에서 `guaranteed`가 될 수 없고 사실상 `offered`(포인터)로 떨어진다.
3. **이 저장소의 실측에서 "제어기 주입(on)"과 "host 자동 로드(native)"의 준수율은 구분되지 않았다.** Stage P에서 −2.5%p `inconclusive`, Stage C에서 37/40 대 38/40이다. 같은 실측에서 on의 토큰은 2–4배였다. 차별점은 준수율이 아니라 false complete 억제(제어기 verify)와 재현성·감사(digest pin·render fact)에서 나왔다. "사용 증거" 쪽도 업계 최선은 **호출 사실**(Codex OTel, Claude `/skill-doctor`, OpenHands `invoked_skills`)까지이고, 준수는 사전등록 외부 oracle(v2 C-skill) 말고는 아무도 재지 않는다.

---

## 11. agentFlow v2 시사점과 권고

### 권고: "필수 소수는 제어기 주입(현행 유지) + 나머지는 explicit-only host 사본 카탈로그"라는 2층 구조를 5단계 이관 기준으로 채택하되, 아래 조건을 붙인다.

1. **attach(주입)는 "모든 턴에 지켜야 하는 소수 규칙"에만 쓴다.** 노드당 스킬 합계는 Claude hook 채널 10,000 B 안에 들어가게 한다. P1·P2·S2를 빼고 남는 몫이므로 실질적으로 **약 5–6 KB 이하**다 `[추정]`. issue #100의 24 KB 목표는 `render.max_tokens` 8,000(≈32 KB) 안에는 들지만, 1단계 사용자 세션에서 `scope: full` 제출을 막는다. 두 예산을 함께 `af skill check`의 경고로 보이게 한다(V27의 `headroom_needed`와 같은 보고형). 큰 참조 문서는 `files_available` 포인터로 둔다. 이것은 Claude가 권하는 "SKILL.md 500줄, 나머지는 별도 파일"과 같은 progressive disclosure 모양이다.
2. **나머지 다수 스킬은 host 사본(`skill_export.rs`)으로 둔다.** 현재 사본은 명시 호출을 강제한다(`disable-model-invocation: true`). Claude에서는 이 경우 **설명도 context에 들어가지 않아서**(§7.1) 모델이 존재를 모른다. 혼합안의 "설명을 보고 고르게 한다"를 실현하려면 사본을 implicit 허용으로 바꿔야 한다. 그러면 같은 스킬이 attach된 노드에서 중복 주입이 생기므로(K-S8), **attach된 이름은 explicit-only, 미attach 이름만 implicit 허용**으로 나누는 것이 맞다. 이 변경은 설계 §11 host 사본 문장과 `skill_export.rs` 불변("always true")을 바꾸므로 **설계를 먼저 개정**해야 한다(AGENTS.md 규칙). Stage C 동결 대상(진입 스킬·P1·kit 스킬 바이트)과는 무관하다 `[추정]`.
3. **implicit 층은 "측정하지 않는 편의"로 정직하게 표시한다.** `render.emitted`에 없는 스킬이므로 status와 `af skill list`에 `delivery: host-implicit(unobserved)`로만 보인다. 사용 관측은 Codex OTel·Claude 호출처럼 **호출 사실**까지만 spool로 수집하고(v1 `record-skill-read.py`의 관측 범위), gate나 `next()` 입력으로는 쓰지 않는다(v1 #181 교훈, AGENTS.md 자기신고 금지).
4. **pstack식 라우팅 표는 채택하지 않는다.** 표 해석이 결국 모델 판단이고 증거가 자기 인용뿐이라, v2가 이미 가진 결정적 attach보다 약하다. 진입 스킬 바이트도 바뀐다(Stage C 동결). 대신 Codex의 **shadow 결정적 selector** 발상을 차용 후보로 둔다. 모델 카탈로그를 바꾸지 않고 "어떤 스킬이 붙었어야 했나"를 기록만 하는 방식이고, 5단계 `routed` cause의 사전 측정에 쓸 수 있다 `[추정]`.
5. **남은 결함부터 닫는다.** (a) kit `candidate` 거부 미구현(`skillset.rs:519-521`). (b) Codex `inject_render.max_bytes`가 미측정(`None`)이다. Codex 자체가 explicit 본문을 8,000 B에서 자르므로 hook `additionalContext` 상한도 측정해 `bounded_render`를 Codex에도 적용해야 한다 `[추정 — 미측정]`. (c) 3단계 launcher(`--append-system-prompt-file`)가 들어오기 전까지는 큰 스킬의 `guaranteed` 주장이 불가능함을 status에 계속 표시한다(이미 `scope: suffix` 투영으로 하고 있음).

**측정 관점**: on−native 효과가 구분되지 않는다는 실측(Stage P/C)은 "모든 스킬을 주입해야 한다"는 가정을 약하게 하고, 위 2층 구조를 지지한다. 단 n이 작고 확증 단계가 아니므로 `inconclusive`가 정식 상태다(AGENTS.md 측정 규칙). 2층 구조의 채택 자체는 측정을 요구하지 않는다. team·project tier는 `custom`이다. 하지만 "implicit 층이 주입 층과 같은 준수를 준다"는 주장을 하려면 C-skill H-S1(주입 ≥ implicit)을 사전등록으로 확증해야 한다.
