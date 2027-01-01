# agentFlow #101 skill 주입 주장 검증 (G2)

네 저장소 모두 issue에 고정된 sha에서 fetch에 성공했다(대체 브랜치 없음).
- OpenCode: anomalyco/opencode@6d1c444b8c53da667b51ed45b0a7c0aca1174674 (경로는 packages/core/src 기준)
- Gemini CLI: google-gemini/gemini-cli@0ac57c029b848d109eef940afe0db4b5a0c3dad0
- Hermes: NousResearch/hermes-agent@c314285f077e91937c995d419b9fa40af9eb4981
- DeepAgents: langchain-ai/deepagents@41a282c83d32a66161c8256d8ffc8084f29b65be (경로는 libs/deepagents 기준)

## 1. OpenCode

### (a) 카탈로그는 permission/description/autoinvoke 필터를 거쳐 system instructions에 들어간다 — CONFIRMED
- skill/instructions.ts:62-66
  `Skill.available(yield* skills.list(), permissions)` / `skill.description === undefined || skill.autoinvoke === false ? [] : [...]`
- permission 필터: skill.ts:33-34 (`Permission.evaluate("skill", skill.id, permissions).effect !== "deny"`)
- 조합: session/context.ts:146-153 (`Instructions.combine([... loaded.skills, ...])`). 시스템 파트로 렌더: session/model-request.ts:118 (`...SystemPart.make(Instructions.join(input.initial))`)
- 보충 설명: baseline은 세션에서 처음 관측한 값으로 고정된다(session/instruction-state.ts:160-168, `initial_values`). 이후 카탈로그가 바뀌면 그 변화분이 history 중간에 `system` 메시지로 덧붙는다(skill/instructions.ts:35-46, instruction-state.ts:44-58, runner/to-llm-message.ts:257-258).

### (b) `skill(id)` 호출 → `<skill_content>`로 감싼 본문이 tool result로 돌아오고, 리소스는 목록만 준다 — CONFIRMED
- tool/plugin/skill.ts:57-63
  `const files = yield* skills.files(skill.id)` / `return { name: skill.name, ...(yield* Skill.prepare(fs, skill, files)) }` / `content: output.output`
- skill.ts:43-55: `<skill_content name=...>` + body + `<skill_files>` 안의 `<file>` 경로 목록. 파일 목록은 최대 10개로 샘플링된다(skill.ts:69, 88: `.slice(0, 10)`). 리소스 본문은 주입하지 않는다.
- 실행 전에 `permission.assert`를 거친다(L51-56).

### (c) 명시 mention → user 메시지, 중복 본문 dedupe — PARTIAL
- user role: runner/to-llm-message.ts:239-250
  `...(message.skills ?? []).flatMap((skill) => (skill.text === undefined ? [] : [Message.text(skill.text)]))` → `role: "user"`
- dedupe: session/prompt.ts:62-66
  `const name = prepared.get(attachment.id)` / `if (name !== undefined) return { id, name, mention }` (text 없음)
- 보충 설명: dedupe 범위는 **한 prompt 입력 안에서 같은 id가 반복될 때**뿐이다. 이전 턴에 이미 들어간 본문과 비교하는 turn 간 dedupe는 코드에 없다. 남은 것은 모델에게 주는 안내문뿐이다(skill/instructions.ts:29: "A skill that is already present this way does not need to be invoked again.").

### (d) compaction/history는 활성 본문을 재주입하지 않는다 — CONFIRMED (보충 있음)
- session/history.ts:184-191: 가장 최근 compaction의 seq 이후 row만 읽는다(`compaction ? gte(SessionMessageTable.seq, compaction.seq) : undefined`). 활성 skill을 추적하거나 다시 넣는 코드는 없다.
- 보충 설명: summary compaction은 keepID 이후 메시지를 텍스트로 재구성한다(history.ts:223-256). 이때 명시 mention으로 들어간 skill 본문은 그대로(`[Skill activated: name]\n${skill.text}`, recent-text.ts:24-26) `<recent-context>` user 메시지에 실린다(to-llm-message.ts:275-285). tool-result로 들어간 skill 본문은 1,250자로 잘린다(recent-text.ts:6, 50). 결국 "재주입"은 아니고, 남겨 둔 꼬리에 있던 것만 사본으로 이어진다.

## 2. Gemini CLI

### (a) system instruction에는 name/description/location만 들어간다 — CONFIRMED
- packages/core/src/prompts/promptProvider.ts:166-175
  `skills.map((s) => ({ name: s.name, description: s.description, location: s.location }))`
- 렌더: prompts/snippets.ts:314-333 (`<available_skills>`). 비활성 skill 제외: skills/skillManager.ts:152-153.

### (b) `activate_skill`은 본문 + 리소스 디렉터리 목록을 tool response로 반환한다 — CONFIRMED
- packages/core/src/tools/activate-skill.ts:142-151
  `llmContent: \`<activated_skill name=...><instructions>${skill.body}</instructions><available_resources>${folderStructure}</available_resources>\``
- 그 밖에 skill 디렉터리를 workspace context에 추가한다(L134-136). 컨텍스트 주입이 아니라 읽기 권한을 넓히는 동작이다.

### (c) 명시 `/skill-name` → 합성 model functionCall + user tool-result — CONFIRMED
- packages/cli/src/services/SkillCommandLoader.ts:45-53: `type: 'tool', toolName: ACTIVATE_SKILL_TOOL_NAME, ... postSubmitPrompt`
- packages/cli/src/ui/hooks/useGeminiStream.ts:2201-2215: `addHistory({ role: 'model', parts: [{ functionCall ... }] })` 다음에 `addHistory({ role: 'user', parts: tool.response.responseParts })`

### (d) masking 면제, 그러나 full compression은 요약한다 — CONFIRMED (보충 있음)
- context/processors/toolMaskingProcessor.ts:39-44: `const UNMASKABLE_TOOLS = new Set([ACTIVATE_SKILL_TOOL_NAME, ...])`. 다른 서비스에도 같은 면제가 있다: context/toolOutputMaskingService.ts:36-37 (`EXEMPT_TOOLS`).
- context/chatCompressionService.ts:665-675: `{ role: 'user', parts: [{ text: finalSummary }] }, ..., ...historyToKeepTruncated`
- 보충 설명: 요약 전에 `truncateHistoryToBudget`(L364-430)가 모든 functionResponse를 예산 초과 시 잘라내는데, activate_skill 면제가 없다. 이 결과(`truncatedHistory`)를 split하므로 **보존 꼬리(historyToKeep) 안의 skill 본문도 잘릴 수 있다**(L523, 563). `isSkillActive`(skillManager.ts:210)를 쓰는 곳은 없어서 재주입도 없다.

## 3. Hermes

### (a) 기본 경로: 카탈로그 → `skill_view` → tool output — CONFIRMED
- tools/skills_tool.py:613-713 (`def skill_view(...)` → `return _json(result)`, `"content": rendered_content`)
- 카탈로그는 system prompt stable tier에 들어간다: agent/system_prompt.py:301-314, 757 (`build_skills_system_prompt`, `<available_skills>`).

### (b) 명시 `/skill` → user 메시지 — CONFIRMED
- agent/skill_commands.py:843-853 ("Build the user message for a skill slash command"), 366-416 (`_build_skill_message`)
- cli.py:1339-1341 → `_queue_loaded_skills` → cli.py:1296-1298 `self._pending_input.put(msg)` (사용자 입력 큐)
- 보충 설명: 같은 빌더를 auto_load/preload도 쓴다. 그래서 docstring이 "user/system message payload"다(L374).

### (c) `skills.auto_load` 전체 본문을 stable system prefix에 두고 compression/model switch에도 재사용한다. missing은 로그를 남기고 건너뛴다 — CONFIRMED
- agent/system_prompt.py:317-341 ("resolved once per agent lifecycle ... byte-stable across model switches, compression"), L335 `logger.warning("skills.auto_load: skill(s) not found or disabled, skipped: ...")`
- stable 배치: system_prompt.py:763-764 `stable_parts.extend(_auto_load_parts(agent))`
- 전체 본문 렌더: skill_commands.py:1000-1028 (`_load_skill_blocks` → `_render_skill_block`)

### (d) compression 시 `SKILL_PRUNED` 마커 + 재읽기 지시 — CONFIRMED
- agent/context_compressor.py:856-866: `SKILL_PRUNED_MARKER_PREFIX = "[SKILL_PRUNED:"` / `reload with skill_view(name='{skill_name}')`
- 수집/재삽입: L888-916, L3907-3932 (`_reinject_pruned_skill_markers`)
- agent/context_compressor_tail.py:156-174: `with_skill_safety_rule`가 마커가 있을 때 SKILL_SAFETY_RULE을 한 번 붙인다.
- 보충 설명: 본문 자체는 재주입하지 않고 마커만 남긴다. 막 로드한 skill_view 본문은 Phase-1 prune에서 보호된다(context_compressor.py:1079-1116).

### (e) load 시 template/inline shell 전처리와 dependency `pm.ensure` 실행 — CONFIRMED (보충 있음)
- tools/skills_tool.py:669-695: `_preprocess_skill(...)` / `import pm` / `pm.ensure(dep)`
- 보충 설명: inline shell은 기본이 꺼져 있다(agent/skill_preprocessing.py:152-154: `template_vars` 기본 True, `inline_shell` 기본 False, community hub skill 제외). `/skill` 경로는 `skill_view(preprocess=False)`로 부른 뒤(skill_commands.py:266) `_build_skill_message`에서 전처리한다(L377). `pm.ensure`는 preprocess 플래그와 무관하게 실행되므로 `/skill`·auto_load에서도 돈다.

## 4. DeepAgents

### (a) 메타데이터 카탈로그가 매 model request마다 system message에 append된다 — CONFIRMED
- deepagents/middleware/skills.py:1136-1164 (`new_system_message = append_to_system_message(request.system_message, skills_section)`). wrap_model_call/awrap_model_call(L1320-1356)이 매 호출 `self.modify_request(request)`를 실행한다.
- description은 1024자로 잘린다(L173, 521-533).

### (b) 자동 선택 본문은 `read_file` ToolMessage, `pinned_skills` 본문은 frontmatter를 뺀 HumanMessage이고 pin은 소비된다 — CONFIRMED
- 자동: 프롬프트가 read_file을 지시한다(skills.py:888: `Use read_file on the path ... Pass limit=1000`)
- pin: skills.py:845-856
  `return (content[match.end() :] if match else content).rstrip()` / `HumanMessage(content=f'<skill name=... path=...>\n{body}\n</skill>', ...)`
- 소비: L860 `update = {"pinned_skills": Overwrite([])}`. before_model에서 실행된다(L1258-1278).
- 크기 제한: pin은 10MB를 넘으면 건너뛴다(L163, 845-847). read_file은 기본 100줄이라서 프롬프트가 limit=1000을 권고한다.

### (c) `allowed-tools`는 권고일 뿐이고, `metadata.include_tools`가 skill read 성공 뒤 tool 노출과 실행을 게이트한다 — CONFIRMED
- 권고: skills.py:337-345 (docstring "Tool names the skill recommends using"). 실제로는 카탈로그 문구로만 쓰인다(L1110-1111). 강제하는 코드는 없다.
- 게이트: _skill_tools.py:265-300 (`ToolMessage and message.status != "error"` 또는 pinned HumanMessage), 218-244 (`_classify`). 실행: skills.py:1370-1385 (`wrap_tool_call`는 `_disclosed_record`에 있는 tool만 resolver로 붙이고, 나머지는 invalid tool이 된다).

### (d) compaction 뒤 read/pin anchor를 잃으면 skill tool이 회수된다 — PARTIAL
- tests/unit_tests/middleware/test_skill_tools.py:135-153: `assert "create_customer_request" not in bound_tool_names(model.call_history[2])` / `_skill_tools_disclosed == {}`
- 보충 설명: 테스트는 **read anchor**만 다룬다. pin anchor는 같은 로직(_skill_tools.py:288-290)으로 회수된다고 코드에서 추론할 수 있지만, 그것을 고정하는 테스트는 없다. summarization은 pinned skill을 재주입하지 않는다.

## 주장이 놓친 새 주입 경로
1. OpenCode: 카탈로그 변경분을 history 중간 `system` 메시지로 주입 — skill/instructions.ts:35-46, session/instruction-state.ts:44-58, runner/to-llm-message.ts:257-258
2. OpenCode: `type: "skill"` 메시지(`session.skill.activated` 이벤트) → user role — session/message-updater.ts:176-186, runner/to-llm-message.ts:255-256
3. OpenCode: summary compaction의 `<recent-context>`가 skill 본문 사본을 운반 — session/recent-text.ts:24-26, 60-61; runner/to-llm-message.ts:275-285
4. Gemini: subagent(local-executor)의 system prompt에도 카탈로그를 붙인다 — packages/core/src/agents/local-executor.ts:1442-1455
5. Hermes: `hermes -s <skill>` preload 본문을 CLI system_prompt 끝에 붙인다 — cli.py:1009-1010, agent/skill_commands.py:953-980. gateway·kanban·oneshot도 같은 경로를 쓴다(gateway/session_policy.py:760, gateway/session_kanban.py:386, hermes_cli/oneshot.py:132)
6. Hermes: 대화 중 카탈로그 변경을 per-turn user-message note로 전달 — agent/skills_index_delta.py:1-14, 25-29; agent/turn_context.py:27
7. Hermes: stacked `/a /b`(최대 5개)와 bundle 명령이 여러 본문을 한 user 메시지로 넣는다 — agent/skill_commands.py:862-901, cli.py:1300-1306
8. DeepAgents: include_tools로 노출한 tool schema를 anchor 뒤 inline `SystemMessage`로 삽입한다(Anthropic/OpenAI). 그 밖의 모델은 bind_tools로 붙인다 — middleware/_skill_tools.py:320-340, skills.py:1302-1318
