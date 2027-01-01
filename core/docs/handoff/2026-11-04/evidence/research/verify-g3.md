# G3 검증 — skill 주입 경로 (issue #101 주장 대조)

읽은 커밋 (모두 지정 sha에서 checkout 성공):
- obra/superpowers `2ce8aa15d05bd57213e6f746f953aafb7ded7a8b`
- openai/codex `61635845491fd720bb49909466aa19fe5633c773` (default branch --depth 50 후 checkout)
- OpenHands/software-agent-sdk `77e7ce75c7c10d3604308cefd986575daa186ff0` (같은 절차)
- chonamdoo/agent-flow `b421c9771eabb24482b78865cba163c17a382318`

소스는 `<src>/<name>`에 있다. 코드는 실행하지 않았다(grep/sed/cat만 사용).

## 1. Superpowers

### (a) matcher `startup|clear|compact`, `resume` 없음 — CONFIRMED
`hooks/hooks.json:3-5`
```
"SessionStart": [
  {
    "matcher": "startup|clear|compact",
```
Cursor용 `hooks/hooks-cursor.json:4-6`에는 matcher가 아예 없다(`sessionStart` 전체).

### (b) `using-superpowers/SKILL.md` 전문을 additionalContext로 반환 — CONFIRMED
`hooks/session-start:20-22`
```
skill_md="${PLUGIN_ROOT}/skills/using-superpowers/SKILL.md"
if [ -r "$skill_md" ]; then
  using_superpowers_content="$(<"$skill_md")"
```
`:41`에서 `<EXTREMELY_IMPORTANT>`로 감싼다. `:71-83`은 플랫폼별로 필드를 하나만 내보낸다: Cursor는 `additional_context`, Claude Code·Muse는 `hookSpecificOutput.additionalContext`, Copilot과 미상 플랫폼은 최상위 `additionalContext`. 주석(`:47-48`)은 Claude Code가 두 필드를 중복 제거 없이 모두 읽기 때문에 하나만 낸다고 설명한다.

### (c) 나머지 skill은 host Skill tool에 맡기고, compaction 시 bootstrap만 재주입 — PARTIAL
- plugin 코드만 보면 맞다. `hooks/session-start:41`: "For all other skills, use the 'Skill' tool". hook은 compact에서도 bootstrap 하나만 다시 낸다.
- 다만 저장소 자체가 host 동작을 다르게 적고 있다. `tests/skill-size/test-skill-size.sh:4-6`:
  ```
  # After a compaction, Claude Code re-attaches each invoked skill truncated to
  # 20,000 characters (#2481). Anything past the cut is gone from the agent's
  ```
  즉 compaction 후 호출됐던 skill을 다시 붙이는 주체는 plugin이 아니라 host다(20,000자 절단). 그래서 "모든 활성 skill이 재주입되지 않는다"는 말은 plugin 층에서만 성립한다. 이 host 동작 자체는 이 저장소 코드로 검증할 수 없다(주석 근거). 저장소는 이 한도를 CI 테스트로 고정한다(`LIMIT=20000`, `:16`).

## 2. OpenAI Codex CLI

### (a) 카탈로그는 system/developer 지시에, `$name` 언급은 그 턴에 본문 주입 — CONFIRMED
- 카탈로그 fragment의 role은 developer다. `ext/skills/src/fragments.rs:42-48`
  ```
  impl ContextualUserFragment for AvailableSkillsInstructions {
  ...
      fn role(&self) -> &'static str { "developer" }
  ```
  턴 입력으로 렌더된다(`extension.rs:402-431`, `CatalogSurface::TurnInput`). world-state가 켜진 경우에는 world-state 섹션으로 들어간다(`!host_catalog_in_world_state`, `catalog_delta.rs`).
- 본문 fragment의 role은 **user**다. `fragments.rs:87-94`
  ```
  impl ContextualUserFragment for SkillInstructions {
  ...
      fn role(&self) -> &'static str { "user" }
  ```
  `<skill>…</skill>` marker로 감싼다(`:104-106`).
- `$` sigil의 정의는 `skills/src/mentions.rs:41` `const TOOL_MENTION_SIGIL: char = '$';`이다. 선택은 `ext/skills/src/selection.rs:21-80`이 한다. `UserInput::Skill`/`Mention`은 경로로, 텍스트의 `$name`은 `entry.enabled && entry.name == name`으로 고른다. 고른 skill의 본문은 `extension.rs:435-479`에서 그 턴의 fragment로 push된다.

### (b) 명시 skill 본문을 8,000 bytes에서 자르고 경고 — PARTIAL
- 상수는 `ext/skills/src/render.rs:25` `const MAX_SKILL_PROMPT_BYTES: usize = 8_000;`이다. 절단 함수는 `render.rs:1206-1207`(`truncate_utf8_to_bytes`, char 경계)이다.
- 확장 경로는 항상 자른다. `extension.rs:448-452`
  ```
  let (contents, truncated) =
      truncate_main_prompt_contents(read_result.contents.as_str());
  ... "Skill `{}` exceeded the main prompt context limit and was truncated."
  ```
- 그러나 core가 직접 부르는 host 경로는 agent-plugin skill만 자른다. `host_prompt.rs:79`
  ```
  let (contents, truncated) = if self.outcome().is_agent_plugin_skill(skill) {
      truncate_main_prompt_contents(&contents)
  } else { (contents, false) };
  ```
  일반 host(로컬) skill 본문은 이 경로에서 잘리지 않는다. 따라서 "명시 skill 본문은 일률 8,000B"는 과잉 일반화다.
- 별개로 카탈로그 메타데이터에도 8,000 상수가 있다. 이것은 **문자** 단위다: `render.rs:23` `DEFAULT_SKILL_METADATA_CHAR_BUDGET = 8_000`. context window를 알 때는 그 2%를 토큰으로 쓴다(`:26`, `:180-194`). 설명은 1,024자로 절단한다(`:27`). 둘을 혼동하기 쉽다.

### (c) implicit-invocation 정책 파일과 키 — CONFIRMED(키 이름 정정)
- 정책 파일은 `agents/openai.yaml`이다(`skills/src/metadata.rs:26` "Parses `agents/openai.yaml`"). 키는 `policy.allow_implicit_invocation`이다(`metadata.rs:55`). `disable-model-invocation`은 Codex에 없다(OpenHands 쪽 이름).
- 기본값은 true다. `skills/src/model.rs:23-27` `.and_then(|policy| policy.allow_implicit_invocation).unwrap_or(true)`
- 효과는 카탈로그에서 숨기는 것뿐이다. 명시 호출은 여전히 가능하다. `ext/skills/src/provider/host.rs:166-168`
  ```
  if !skill.allows_implicit_invocation() {
      entry = entry.hidden_from_prompt();
  }
  ```
  `provider/executor.rs:304-308`도 같다.

### (d) skill 호출 시 OTel/telemetry 이벤트 — CONFIRMED
- `otel/src/skill_invocation.rs:41-51`은 `tracing::event!`로 `event.name = "codex.skill_invocation"`, `skill.name`, `turn.id`를 낸다.
- 호출 지점은 셋이다. 명시(`extension.rs:484`, `InvocationType::Explicit`, Host가 아닌 skill만), read tool의 implicit(`tools/read.rs:392-397`), 셸 명령으로 SKILL.md나 scripts에 접근한 것을 implicit로 판정하는 경로(`invocation.rs:55-66`, `:90-106`).
- 분석 이벤트는 `analytics/src/client.rs:385` `track_skill_invocations`이다. metric은 `codex.skill.turn.duration_seconds`(`ext/skills/src/telemetry.rs:80-81`)와 `codex.thread.skills.*`(`otel/src/metrics/names.rs:93-97`, truncated 카운트 포함)이다.

### (e) compaction 시 동작 — 확인(주장에 내용이 없어 사실만 기록)
- 카탈로그는 새 listing·새 예산으로 다시 시작한다. `ext/skills/src/catalog_delta.rs:3` "Compaction starts a fresh listing and budget." 그리고 `:104-105` "A full render, including the one requested by compaction, always starts from the bounded initial listing."
- 선택된 skill 본문은 contextual fragment로 분류된다. `core/src/context/contextual_user_message.rs:28` `codex_skills_extension::is_skill_prompt_fragment`
  `core/src/event_mapping.rs:127-128`은 contextual 내용을 UserMessage에서 제외한다(`return None`). 그러면 `core/src/compact.rs:588` `collect_user_messages`의 보존 대상에서 빠진다. 결론적으로 로컬 compaction 후 skill 본문은 남지 않고, 다시 `$name`을 언급해야 재주입된다. 이것은 코드 흐름에서 추론한 것이다. remote compaction(`compact_remote_v2*.rs`)은 확인하지 않았다.

## 3. OpenHands software-agent-sdk

### (a) always-on / keyword trigger 자동 주입, path trigger 존재 — CONFIRMED
- trigger 종류: `openhands/sdk/skills/trigger.py:19` `KeywordTrigger`, `:29` `TaskTrigger`, `:39-47` `PathTrigger`(`paths` glob)
- 분류: `context/agent_context.py:335-358`. trigger 없는 legacy skill은 `<REPO_CONTEXT>`에 전문이 들어간다(system message suffix, always-on). AgentSkills 형식이거나 trigger가 있으면 `<available_skills>` 목록에 들어가는데, `disable_model_invocation`이면 목록에서 빠진다.
  ```
  if s.is_agentskills_format or s.trigger is not None:
      # Path rules force disable_model_invocation ...
      if not s.disable_model_invocation:
  ```
- keyword 주입: `agent_context.py:517-574` `get_user_message_suffix`. 들어가는 곳은 user `MessageEvent.extended_content`다(`conversation/impl/local_conversation.py:1925-1946`).
- path 주입: `agent_context.py:576-619` `get_tool_use_suffix`가 `<EXTRA_INFO>` 블록을 만들어 **ObservationEvent.extended_content**(tool 결과 쪽)에 붙인다(`local_conversation.py:619-647`).

### (b) trigger된 skill은 대화당 1회 주입 — CONFIRMED (단 compaction 공백 있음)
- keyword는 `skip_skill_names=self._state.activated_knowledge_skills`(`local_conversation.py:1928`)로 거르고, 주입 후 `extend`한다(`:1940`).
- path rule은 `state.activated_path_rules`가 거른다(`conversation/state.py:139-146` "dedup rule injection once per conversation", `local_conversation.py:636-643`).
- 공백: `local_conversation.py:1930-1932`에 `# TODO(calvin): we need to update self._state.activated_knowledge_skills so condenser can work`라는 주석이 있다. condenser가 해당 이벤트를 요약해 지워도 이름은 activated 목록에 남는다. 그러면 같은 keyword로 다시 주입되지 않는다(추론).

### (c) 크기 제한 — 실재하는 것
- description은 1,024자에서 절단한다. `skills/skill.py:236` `MAX_DESCRIPTION_LENGTH: ClassVar[int] = 1024`, `:675-698` `maybe_truncate`와 notice
- 카탈로그 `to_prompt(..., max_description_length=1024)`는 `skills/skill.py:1495`
- 본문 inline `!`cmd`` 출력은 50 KiB로 절단한다. `skills/execute.py:29` `MAX_OUTPUT_SIZE = 50 * 1024`, `:83-85`
- skill **본문 전체**, REPO_CONTEXT, keyword·path 주입분, `invoke_skill` 결과(`tool/builtins/invoke_skill.py:118-123`)에 대한 skill 전용 크기 상한은 찾지 못했다.

## 4. agentFlow v1

### (a) phase·profile·path·concern + dependency로 required 계산, owned-source `taskTerms`가 required를 만들 수 있음 — CONFIRMED
- `src/agent_flow/core/skill_resolver.py:499-705` `resolve_phase_skills`. 순서는 phase 선언(`:557-560`), catalog activation(`:625-660`), profile 표(`:662-678`), external match(`:680-705`)다. 이어 `expand_dependencies`(`:723`)가 붙는다.
- owned 승격의 근거는 `:650-660`이다.
  ```
  if activation == ACTIVATED_BY_TASK_TERMS and entry.source not in OWNED_SOURCES:
      optional_names.append(entry.name)
  ```
  else 분기에서 required가 된다. `OWNED_SOURCES = {"project-local","project","bundled"}`(`:1523`)
- 모순: docstring `:517-522`는 "`task_text`는 offered까지만 만든다"고 하는데, 코드는 owned source의 taskTerms를 required로 만든다. 주석 `:653`이 이 예외를 설명한다.
- external: `core/skill_matching.py:100-173` `match_external`은 concern이나 pin만 REQUIRED로 만든다(`:143-144`).

### (b) 프롬프트는 주로 read plan(이름·경로·짧은 설명·SHA)이고, architecture contract와 선택된 `requires_docs`만 inline — CONFIRMED
- inline 판정: `skill_resolver.py:815` `inline=skill.name == contract_name`, `requires_docs`는 `:827-849`(`inline=True, selected=selected`)
- read plan 줄: `:1174-1181`
  ```
  if delivery.inline:
      lines.append(f"- Apply inline body {index} below{digest}; ...")
  else: ... f"- Read `{path}`{digest}.{body}"
  ```
  요약은 첫 문장을 140자로 자른다(`:1221` `_SUMMARY_MAX_CHARS = 140`, `:1229-1235`).
- 보충: reviewer role은 inline 본문만 받는다(`:1196-1199`). 나머지는 provenance(경로·SHA·bytes·route) 목록이다(`:1200-1208`).

### (c) project/local skill은 디스크에 두기만 하면 code phase에서 활성, selector가 좁힘 — CONFIRMED
- `skill_resolver.py:1497-1516` `entry_can_activate`: `if entry.source in PLACEMENT_SOURCES: return True`. `PLACEMENT_SOURCES = {"project-local","project"}`(`:1519`)
- phase를 선언하지 않으면 기본값은 `CODE_PHASES`다(`:1368` `workflow_phases=phases or CODE_PHASES`, 정의는 `:76-`: implement, implement-fix, red, green, refactor, diagnosis-cleanup…).
- selector가 없으면 `ACTIVATED_BY_PLACEMENT`(`:1541-1546`). selector를 빈 값으로 선언하면 비활성이다(`:1504-1507`).

### (d) read hook은 기록하고 completion은 그것을 증거로 쓰지 않음 — CONFIRMED (hook 주석은 낡음)
- `core/local_skills.py:472-473` "L2: 강제는 자기신고 하나로 한다. 관측은 진단에만 쓴다." 그리고 `:519-526`에서 marker `skill-use-evidence`가 `verified|unavailable`인지만 대조하고, 관측은 `_use_evidence_diagnosis`(진단)로만 쓴다.
- 대가도 명시돼 있다. `:481-482` "읽지 않고 `verified`라고 적으면 이제 통지 없이 통과한다." 즉 실제 강제는 **자기신고 marker**와 reviewer delivery 기록(`:485-517`)이다. v2 AGENTS.md의 "자기 신고를 완료 증거로 쓰지 않는다"와 정면으로 다르다.
- `scripts/hooks/record-skill-read.py:4-6`의 docstring "판정은 runner의 completion gate가 한다"는 현재 gate 코드와 맞지 않는다(낡은 주석). hook은 항상 exit 0이고 append-only다(`:4`, `:8`).

### (e) external skill byte 예산 — CONFIRMED
- `core/skill_matching.py:61` `required_budget_bytes: int = 24_000`. 개수 캡은 `required_max = 6`, `offered_max = 20`(`:56-57`)이다.
- `:223-245` `_within_budget`: 초과분은 offered로 강등한다. 경계를 넘긴 문서 하나는 포함하고 멈춘다(실제 상한은 budget + 마지막 문서). 예산은 어휘 휴리스틱 tier에만 걸린다. profile이 이름으로 선언한 skill과 dependency에는 걸리지 않는다(`:229-231`). profile에서 `0`으로 끌 수 있다(`:58-60`, `:94`, `:366`).

## 주장이 놓친 주입 경로
1. Superpowers OpenCode V1: `.opencode/plugins/superpowers.js:244-263`. `experimental.chat.messages.transform`이 첫 **user** 메시지 parts 앞에 bootstrap을 넣는다(system이 아님, `:236-238` 사유 주석). 매 agent step마다 재평가하고, `EXTREMELY_IMPORTANT` 문자열로 중복을 막는다. child(task subagent) 세션은 제외한다(`:255-260`).
2. Superpowers OpenCode V2: `.opencode/plugins/superpowers.js:~270-290` `setup()`. `ctx.skill.transform`으로 모든 SKILL.md를 native Skill로 등록하고, `ctx.session.hook("context")`로 bootstrap을 넣는다.
3. Superpowers Pi: `.pi/extensions/superpowers.ts:23-29`. `session_start`·`session_compact`에서 `injectBootstrap = true`로 두고, `context` 이벤트(`:35-55`)에서 compactionSummary 뒤에 user role 메시지를 삽입한다. compaction 재주입을 plugin이 직접 한다.
4. Superpowers Gemini: `GEMINI.md:1-2` `@./skills/using-superpowers/SKILL.md`. 파일 include로 상시 주입한다.
5. Codex skills read tool: `ext/skills/src/tools/read.rs:128`, `:371`, `:392-397`. 모델이 tool로 본문을 읽으면 tool output으로 들어가고 implicit 호출로 기록된다. 응답 상한은 `MAX_SKILL_RESPONSE_BYTES = 512*1024`(`tools/mod.rs:55`), resource 상한은 1 MiB(`provider.rs:30`)이고, 8,000B 절단과는 별개다.
6. Codex 셸 접근 기반 implicit 판정: `ext/skills/src/invocation.rs:55-106`. 주입이 아니라 관측이지만, 모델이 `cat SKILL.md`로 읽는 경로가 실재한다.
7. Codex `dynamic_skill_selector/`·`shadow_selection_experiment/`(BM25/LRU 등): 카탈로그 선택 실험으로 보인다. 깊게 보지 않았다(미검증).
8. OpenHands `invoke_skill` tool: `openhands/sdk/tool/builtins/invoke_skill.py:90-123`. progressive disclosure 본문을 tool observation으로 반환한다. `!`cmd``를 실행해 렌더하고(`render_content_with_commands`), `state.invoked_skills`에 기록한다(`state.py:148-154`). `disable_model_invocation` skill은 거부한다(`:109-116`).
9. OpenHands 모델 계열 게이트: `context/agent_context.py:415-432`. 이름이 `claude`/`gemini`인 repo skill은 모델 family가 맞을 때만 REPO_CONTEXT에 넣는다.
10. agentFlow v1 reviewer 전달: `core/local_skills.py:485-517`. runner가 reviewer host에 required skill 문서를 전달했다는 기록(`reviewer_delivery.delivered`)이 completion 조건이 된다. read hook과 별개인 두 번째 전달 경로다.
