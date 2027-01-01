# G1 검증 — 스킬 주입 경로 (issue #100·#101 주장 대조)

모든 대상은 지정된 sha 그대로 fetch 성공 (pi는 badlogic/pi-mono에서 바로 받음). 읽기는 grep/sed/cat만 사용했고, 코드는 실행하지 않았다.
경로는 각 저장소 루트 기준이다. OMP와 pi는 `packages/coding-agent/` 아래(OMP `agent/`, `tui/` 패키지 포함).

| 대상 | sha |
|---|---|
| can1357/oh-my-pi | 594670d6b0b6d5f8080693aad34dedd38b5ebd94 |
| badlogic/pi-mono | f4098474731da814202f3045ff9faa6b322e7fff |
| cursor/plugins (pstack/) | ae5650febf4320793844c12c4adaa937f417f8da |
| taehwandev/moru-core | 335f005dd10b7bfbf2fe78df108dc85d1aea5bd7 |

## 1. OMP

**(a) CONFIRMED (보정 하나)**
- `src/prompts/system/system-prompt.md:43-48`
  > `Matching skill → MUST read \`skill://<name>\` first.` / `<skills>` / `- {{name}}: {{description}}`
- `src/system-prompt.ts:960,975-977`: 카탈로그에서 `hide !== true`인 스킬만 남긴다. 스킬을 읽을 수 있는 도구가 없으면 카탈로그 전체를 비운다.
- 보정: 원문 description이 그대로 들어가지 않는다. `src/extensibility/skill-descriptions.ts:27-31,137-147,367-389`의 `SkillDescriptionCatalog.render()`가 100자 preview로 자르거나, 모델로 압축한 ≤160자·≤12단어 버전을 캐시에서 꺼내 넣는다. 세션 snapshot에 고정된다.

**(b) CONFIRMED**
- `src/internal-urls/skill-protocol.ts:255-263`
  > `const content = await Bun.file(targetPath).text(); return { url: url.href, content, ...`
- read 도구가 이 결과를 tool result로 감싼다: `src/tools/read.ts:3254,3267-3270`.
- read 도구의 일반 상한(3000줄/50KB, `tui/src/tools/streaming-output.ts:11-13`)이 skill://에도 걸리는지는 끝까지 추적하지 못했다.

**(c) CONFIRMED**
- `src/session/messages.ts:1191-1197`
  > `if (isUserInvokedSkillPrompt(m)) { return [{ role: "user", ... attribution: "user"`
- 판별식은 `tui/src/chat/messages.ts:273-274`: `customType === SKILL_PROMPT_MESSAGE_TYPE && attribution === "user"`.
- `/skill`은 `src/modes/skill-command.ts:79-84`에서 `attribution: "user"`를 붙인다.
- 본문은 frontmatter를 제거한 뒤 들어간다: `src/extensibility/skills.ts:845`.

**(d) CONFIRMED**
- `src/task/executor.ts:5074-5085`: `buildSkillPromptMessage(skill, {args:""}, "autoload")` → `sendCustomMessage({customType: SKILL_PROMPT_MESSAGE_TYPE, display:false})`. attribution이 없다.
- 따라서 user 판별에 걸리지 않고, `agent/src/compaction/messages.ts:214-224`의 custom 분기에서 `role: "developer"`가 된다.
- autoload 템플릿은 "user가 호출했다"는 문구 없이 본문과 파일 경로만 담는다(`skills.ts:908-916`).

**(e) CONFIRMED**
- `src/system-prompt.ts:960`
  > `drop skills with frontmatter \`hide: true\` (still loadable via skill:// and /skill:<name>)`
- `skill-protocol.ts`에는 hide 검사가 없다.
- 추가: `disable-model-invocation: true`도 hide로 접힌다(`skills.ts:280`).

**(f) PARTIAL — "본문이 잘리지 않는다"는 틀렸다**
- prune·shake 단계에서는 skill:// read 결과가 보호된다(blank 처리되지 않음).
  - `agent/src/compaction/pruning.ts:80` `protectedTools: ["skill", isSkillReadToolResult]`
  - `shake.ts:51,64`, `tool-protection.ts:12,52-53`
- 요약 compaction에서는 다르다. 요약 구간의 본문은 컨텍스트에서 빠지고 요약으로 대체된다.
  - 요약 입력으로 직렬화할 때 tool result를 2000자로 자른다: `agent/src/compaction/utils.ts:135,140-143,203,255`.
- 압축 뒤 본문을 재주입하는 경로는 찾지 못했다. remote V2는 user가 쓴 메시지만 compaction item 옆에 유지하는데, user가 호출한 skill 메시지도 여기에 포함되도록 넓혀 둔 hook이 있다(`compaction.ts:713-717`).

## 2. pi

**(a) CONFIRMED**
- `src/core/skills.ts:358-386`: 카탈로그에 name/description/location만 XML로 넣는다.
- 안내 문구: "Use the read tool to load a skill's file…" (read가 없으면 bash로, 둘 다 없으면 indirect).
- `disableModelInvocation`인 스킬은 제외한다(L359). 연결부는 `src/core/system-prompt.ts:173-180`.

**(b) CONFIRMED**
- `src/core/agent-session.ts:2243-2246`
  > `const body = stripFrontmatter(content).trim(); const skillBlock = \`<skill name=... location=...>\n...${body}\n</skill>\``
- `:2193`에서 `messageType: "user"`로 실행한다.

**(c) CONFIRMED**
- `src/core/compaction/compaction.ts:1043-1044`: 요약 뒤에 `formatFileOperations`로 `<read-files>` 경로 목록만 덧붙인다. 본문은 붙이지 않는다.
- `src/core/compaction/` 아래에 "skill" 문자열은 0건이다.

**(d) PARTIAL**
- `src/core/skills.ts:14,122-123`: `MAX_DESCRIPTION_LENGTH = 1024`.
- 하지만 초과해도 warning 진단만 내고 스킬을 그대로 로드한다(L315-316, L329 "Still load the skill even with warnings"). 1024자를 넘는 description이 잘리지 않고 프롬프트에 들어간다.

**(e) CONFIRMED**
- `docs/skills.md:44`
  > `A model might fail to load a relevant skill, so use \`/skill:name\` when you need to force it.`

## 3. pstack

**(a) CONFIRMED (skills/ 기준)**
- `pstack/skills/`의 SKILL.md는 58개이고, 그중 57개가 `disable-model-invocation: true`다. 예외는 `skills/setup-pstack/SKILL.md:1-4`(해당 키 없음).
- `automations/benny/skills/` 아래에 SKILL.md가 3개 더 있다. 셋 다 disable이고 plugin.json에 등록되지 않았다. 이를 합치면 61개 중 60개다.

**(b) CONFIRMED**
- `pstack/.cursor-plugin/plugin.json:29-30`: `"skills": "./skills/", "agents": "./agents/"`.
- 루트의 `pstack/plugin.json`에는 이 키가 없다. 두 파일은 내용이 다르다.

**(c) CONFIRMED (형태 차이 있음)**
- poteto-help에는 실제 표가 있다: `skills/poteto-help/SKILL.md:66-85`의 `| ... | [\`/how\`](../how/SKILL.md) |`. L64는 "Read the skill before you recommend it"다.
- poteto-mode는 표가 아니라 고정된 trigger→skill 목록이다(L17-30). 경로 규칙은 L11:
  > `Bundled skills live at \`../<name>/SKILL.md\` from this file`
- L15는 "Cite only principles whose leaf SKILL.md you read"다.

**(d) PARTIAL**
- 일반적인 "주기적으로 다시 읽으라"는 지시는 없다.
- `/loop` tick 단위로 playbook을 다시 읽게 하는 지시는 있다. 범위는 다음 두 playbook에 한정된다.
  - `skills/poteto-mode/playbooks/autopilot-full.md:22` "Each tick re-reads this playbook from trunk"
  - `multi-phase-plan.md:35,42` "Re-read them at every tick."
- compaction 대비로는 pause-safely playbook(poteto-mode L147)만 있다.

## 4. Moru

**(a) CONFIRMED**
- `scripts/workflow_route.py:312-435`: command/platform/concern/surface/doc-graph로 `required_docs`를 계산하고 `RoutedDocuments(required=...)`를 반환한다(L395-433).

**(b) CONFIRMED**
- `scripts/claude_pretool_gate.py:2860,2867-2887`: EDIT_TOOLS일 때만 `delivery_text()`를 호출하고 결과를 `_PENDING_CONTEXT`에 넣는다.
- `:436-472`의 `_emit`이 `hookSpecificOutput.additionalContext`로 내보낸다. Codex runtime에서도 context는 붙는다.
- "첫 편집" 판정은 시점이 아니라 marker 유무다(아래 (e)).

**(c) CONFIRMED (보정 하나)**
- `scripts/agent_required_doc_delivery.py:33-34`: 8 KiB / 24 KiB.
- `:335-341`: frontmatter 제거 후 바이트로 잰다. 넘치는 문서는 "Read these yourself… (too large to include)" 포인터 목록으로 간다.
- 보정: 개별 문서가 8 KiB 이하여도 누적 합계가 24 KiB를 넘는 순간부터는 포인터로 간다.

**(d) CONFIRMED**
- `agent_required_doc_delivery.py:103-149`: `compact_boundary`나 `compacted` 행을 만나면 기록을 초기화한다(L132-137). 성공한 tool result가 현재 본문을 정확한 연속 구간으로 전부 덮은 문서만 "읽음"으로 친다(L149).
- 추가: `required_doc_reuse`가 reused로 표시한 문서도 제외한다(L76).

**(e) CONFIRMED**
- marker `required-docs-delivered.json`을 run evidence 디렉터리에 둔다(L31,70-72). pending 계산 직후 marker를 기록하며, pending이 비어 있어도 기록한다(L86).
- advisory: L16 "It never blocks", gate L2883 "delivery is advisory and must never change a verdict", 실패하면 ""를 반환한다(L88-89).

## 주장에 없던 주입 경로

- **OMP — description 압축 캐시.** `src/extensibility/skill-descriptions.ts:137-147,367-389`. 카탈로그 description은 모델이 압축한 버전이나 100자 preview다(세션 snapshot 고정).
- **OMP — RPC와 ACP 모드의 스킬 메시지.** `src/modes/rpc/rpc-mode.ts:299`, `src/modes/acp/acp-agent.ts:1330`이 같은 `SKILL_PROMPT_MESSAGE_TYPE`을 쓴다(role 판정은 attribution에 따름, 세부는 미추적).
- **pi — compaction 요약의 `<read-files>`.** `src/core/compaction/compaction.ts:1044`, `utils.ts:77-87`. 압축 뒤 읽었던 SKILL.md의 경로만 남는다.
- **pstack — 서브에이전트 정의.** `agents/poteto-agent.md:8`가 "Read the `poteto-mode` skill's `SKILL.md` in full before doing any work"를 강제한다.
- **pstack — always-apply rule.** `skills/setup-pstack/SKILL.md:39,44`가 `~/.cursor/rules/pstack-models.mdc`(`alwaysApply: true`)를 써서 매 대화에 주입되게 한다.
- **pstack — Cursor Custom Mode 상주.** `skills/poteto-help/SKILL.md:56-57`에 따르면 Custom Mode로 쓰면 스킬이 매 턴 컨텍스트에 남고, Enter로 붙이면 "fades as the chat moves on"이다.
- **Moru — 재개 시 SessionStart 주입.** `scripts/claude_continuation_hook.py:366-383,410-416`. SessionStart `additionalContext`에 continuation 요약을 넣는다. `required_docs=reuse|not_recorded` 상태만 알리고 본문은 넣지 않는다.
- **Moru — 일반 policy note.** `claude_pretool_gate.py:654`의 `"Moru policy note: ..."`도 같은 additionalContext 채널로 나간다.
- **Moru — `product-patterns/skills/*/SKILL.md` 묶음.** 존재만 확인했고 주입 경로는 확인하지 못했다.
