# 20+ 스킬 하네스의 다섯 가지 문제: 오픈소스 코드 조사 (2026-11-03)

조사 방식: 정적 읽기만 했다. 후보 코드는 하나도 실행하지 않았다. 각 저장소는 `git fetch --depth 1`로 받은 고정 sha에서 읽었다. README·문서에 적힌 주장은 근거로 세지 않았다.
"코드 확인"은 읽은 코드와 테스트 단언(assertion)으로 메커니즘을 확인했다는 뜻이다. 테스트가 통과하는지는 확인하지 않았다(실행은 다음 단계에서 한다).
제외한 대상(이미 조사함): OMP, pi-mono 코어, cursor pstack, moru-core, OpenCode, Gemini CLI, Hermes, DeepAgents, Superpowers, Codex CLI, OpenHands, agentFlow.
경로 기준: 소스 체크아웃 루트는 `<src>/<name>`이다.

문제 번호: 1=선택, 2=전달, 3=유지(압축·재개 이후), 4=준수 증거(독립 판정자), 5=예산.
표에서 ◎는 기준 통과, △는 부분 통과, ×는 해결 못 함을 뜻한다.

---

## A. 후보별 행

### 1. aaif-goose/goose (구 block/goose) — Rust
- **해결하는 문제**: 1△ 2◎ 3△ (4× 5×)
- **메커니즘**:
  - 요청마다 system prompt의 "prompt parts"를 대화 기록에서 다시 계산한다. 계산은 대화 기록의 투영이다.
  - agent에게 보이는 메시지들의 ToolRequest 인자를 읽는다(`path`, `command` 토큰).
  - 그 경로들의 상위 디렉터리에 있는 `AGENTS.md`/`.goosehints`를 `subdir_hints:<dir>` 키로 system prompt에 넣는다.
  - 모델 판단은 없다.
  - 압축 뒤에는 요약에 남은 메시지만 투영 대상이 된다. 그래서 루트 지시는 다시 주입되고, 중첩 지시는 빠진다. 테스트가 이 동작을 고정한다.
  - SKILL.md 본문은 모델이 호출하는 `load_skill` 도구의 결과로만 전달된다.
- **file:line 체인**:
  - `crates/goose/src/agents/state_machine/ops_toolcalling.rs:883-918` (`prompt_parts`: 대화 순회 → `SubdirectoryHintTracker::record_tool_arguments`)
  - → `crates/goose/src/hints/load_hints.rs:42-70` (경로/명령 토큰 추출) → `:72-102` (`load_new_hints`, `subdir_hints:` 키)
  - → `crates/goose/src/agents/state_machine/inference_preparation.rs:62-63` (`PromptManager::build_system_prompt(session, input.prompt_parts, …)`)
  - → `crates/goose/src/agents/prompt_manager.rs:218-234` (`with_prompt_extras`)
  - 확장 instruction은 이름순으로 정렬한다(캐시 안정성 목적): `ops_toolcalling.rs:914-917`
  - 스킬 목록: `ops_skills.rs:310-318`
  - 컨텍스트 보고: `agents/context_report.rs:274` (`subdir_hints:` → "Subdirectory hints" 항목)
- **테스트**:
  - `crates/goose/src/agents/state_machine/tests/prompt_skill_lifecycle.rs:18-98`
    - `api.calls()[0].system_contains("ROOT_PROJECT_INSTRUCTION")`: 실제 provider 요청의 system에 들어갔는지 단언한다.
    - 중첩 경로를 도구로 건드린 다음 요청에만 `NESTED_PROJECT_INSTRUCTION`이 들어간다(:38-39).
    - `/compact` 이후 루트 지시는 유지되고 중첩 지시는 빠진다(:47-48).
    - 스킬 본문은 system이 아니라 ToolResponse로 들어간다(:72-75).
  - `tests/hooks_lifecycle.rs`: `load_skill`이 PreToolUse/PostToolUse 훅을 발생시키는지, deny 시 본문이 미전달되는지 단언한다.
  - `tests/compaction_lifecycle.rs`: 압축이 도구 짝 단위로 이뤄지는지 단언한다.
- **알려진 실패**:
  - https://github.com/aaif-goose/goose/issues/10330 (subdirectory hints의 재개 안전성 미해결)
  - https://github.com/aaif-goose/goose/issues/13148 (형제 디렉터리마다 같은 AGENTS.md를 중복 로드)
  - https://github.com/aaif-goose/goose/issues/12696 (`load_skill`이 노출되지 않는 경우)
- **라이선스**: Apache-2.0
- **고정 sha**: `cfb67d72f6129ba3c9f68d4c225d8dfcaba18a87`
- **우리 제약 아래 채택 가능성**: 높음(패턴만 가져옴)
  - Rust이고, "요청마다 대화 로그를 투영해 prompt parts를 만든다"는 구조가 우리의 "ledger + policy의 순수 함수"와 같은 모양이다.
  - host 분기도 없다.
  - 결함 ① 경로 추출이 휴리스틱이다. shell 토큰 중 `.` 또는 `/`를 포함한 것을 경로로 본다.
  - 결함 ② 압축 뒤 탈락을 기록하지 않는다. 테스트가 고정만 할 뿐이다.
  - 결함 ③ 예산이 없다.
  - 결함 ④ 스킬 본문은 여전히 모델 호출에 의존한다.
- **증거 수준**: 코드 확인

### 2. affaan-m/ECC (구 everything-claude-code) — Node 플러그인
- **해결하는 문제**: 1△ 2△ 5◎ 4△ (3×)
- **메커니즘**:
  - `resolveTaskContext`는 task query에 대해 BM25와 해시 문자 n-gram 하이브리드 검색을 한다. 모델이 관여하지 않는 결정적 검색이다.
  - 자동 채택에는 보정된 임계값이 있다: `bm25≥20`, 매칭 용어 3개 이상, 2위 대비 1.5배.
  - query에 스킬 이름을 정확히 지시형으로 한 번만 인용한 경우에도 자동 채택한다.
  - 애매하면 `agent-selection-required`가 되고, 이때 provider 호출로 제안을 받는다. 이 경로만 모델 판단이다.
  - 선택 결과는 `receipt`로 남는다. 내용: bindingDigest, selectionDigest, 소스 digest, selectedIds, receiptDigest.
  - 예산:
    - 본문 합계 32000 B를 넘으면 오류 코드 `ECC_CONTEXT_BYTE_BUDGET`로 명시 거부한다.
    - 스킬 수가 8개를 넘으면 `ECC_CONTEXT_SKILL_LIMIT`로 거부한다.
    - 예산에 못 맞추는 후보는 후보 단계에서 미리 뺀다.
  - 런처는 선택된 본문을 `codex exec -` / `claude --print`의 stdin에 조립해 넣는다.
  - 결과에는 `nativeInvocation:'unobserved'`, `taskSuccess:'unverified'`가 명시된다. 자기 신고를 증거로 쓰지 않는다.
- **file:line 체인**:
  - `scripts/lib/context-selection.js:9-11` (`MAX_CANDIDATES=5`, `MAX_SELECTED=8`, `MAX_CONTEXT_BYTES=32000`)
  - → `:207-215` (`candidatesFor`, 검색)
  - → `:248-264` (`selectedClosure`, 정렬된 id, 한도 거부)
  - → `:266-279` (`readSelected`, digest·bytes 재검증, 32000 B 거부)
  - → `:333-424` (`resolveTaskContext`, receipt 생성)
  - → `scripts/lib/context-profile-launch.js:36` (resolve) → `:72-78` (stdin 조립 후 `execute(adapter.command, …, {input})`)
  - 제안만 하는 훅: `scripts/hooks/context-prompt-suggestions.js:44-67`. 본문은 로드하지 않는다.
- **테스트**:
  - `tests/lib/context-selection.test.js`
    - :189 "bounded search uses canonical IDs and deterministic order"
    - :124 receipt가 소스·task 정체를 고정하고 query 원문은 보존하지 않음
    - :138-182 trigger·소스·정책 변경 시 receipt가 무효화됨
    - :347-355 40000 B 본문은 `/budget/`로 거부됨
    - :366 거부 코드가 안정적임
  - `tests/lib/context-selection-admission.test.js:47-51`: 예산 초과 후보가 후보 목록에서 빠짐
  - `tests/lib/context-profile-launch.test.js:20-27`: `options.input`에 query와 본문(`# feature`)이 포함됨(전달 단언)
  - `tests/lib/context-profile-eval.test.js:99-110`: 숨은 검사(hidden check). "주장된 성공 + 실제 변경 없음 → 실패", agent가 심은 grader는 거부
- **알려진 실패**:
  - https://github.com/affaan-m/ECC/issues/2694 (773개 스킬이 listing 예산을 넘음, 선택 메커니즘 부재 — 이 모듈의 동기)
  - https://github.com/affaan-m/ECC/issues/3458 (후속 작업 보류 목록)
  - https://github.com/affaan-m/ECC/issues/3722 (가이드를 "읽음"과 "완료"를 구분하라는 요구)
- **라이선스**: MIT
- **고정 sha**: `b38be6a7f6350964d59328b52f0624e1d1d552d1`
- **우리 제약 아래 채택 가능성**: 중간~높음(설계 차용)
  - receipt digest 바인딩, 오류 코드가 붙은 예산 거부, "unobserved" 표기는 우리 원칙과 같다.
  - 다만 선택 입력이 자유 텍스트 query다. 경로·phase가 아니다(`phase`는 바인딩 필드일 뿐 선택 입력이 아니다).
  - 애매한 경우 모델에게 제안을 받는 경로가 있다. 이 경로는 우리에게 금지다.
  - 예산은 런치 1회 총량이다. turn별·채널별이 아니다.
  - 압축 뒤 유지는 없다. 단발 exec 구조라서다.
- **증거 수준**: 코드 확인

### 3. coder/xum (Mux) — TS 데스크톱 하네스
- **해결하는 문제**: 3◎ 5◎ 1△ (2△ 4×)
- **메커니즘**:
  - 경로 범위 스킬(`paths:`):
    - 성공한 `file_read`/`file_edit_*` 경로가 glob에 맞으면, 그 도구 결과에 스킬 이름 포인터를 영속화한다(본문이 아니다).
    - 상한은 도구 호출당 3개, 경로 범위 스킬 100개다.
  - 압축 이후:
    - 읽힌 스킬 스냅샷(sha256, scope/name 중복 제거)을 `loaded_skills_snapshot` 첨부로 다시 주입한다.
    - 첫 turn에 즉시, 이후 5 turn마다 주입한다.
    - 상한은 스킬 10개, 스킬당 50,000자다. 초과분은 잘라내고 `[Skill body truncated …]`를 붙인다.
    - 첨부 전체는 80,000자 상한이다. 초과 시 "post-compaction context truncated"를 표기하고 생략 수를 센다.
- **file:line 체인**:
  - `src/node/services/agentSkills/pathSkillActivation.ts:17-22,40,47,208` (`takeMatches`)
  - `src/common/utils/skills/skillPaths.ts:14-20` (`MAX_SKILL_PATHS=50`, picomatch `windows:false`: host OS 무관 매칭)
  - → `src/node/services/agentSkills/loadedSkillSnapshots.ts:273-290` (merge·dedupe·`slice(-10)`)
  - → `src/node/services/compactionPendingState.ts:170-200`
  - → `src/node/services/attachmentService.ts:248-288` (`generatePostCompactionAttachments`)
  - → `src/browser/utils/messages/modelMessageTransform.ts:243-263` (최신 user 메시지 앞에 synthetic user 메시지를 끼움)
  - → `src/browser/utils/messages/attachmentRenderer.ts:308+` (`renderAttachmentsToContentWithBudget`)
  - 상수: `src/common/constants/attachments.ts:12,18,26`
- **테스트**:
  - `src/node/services/agentSession.postCompactionAttachments.test.ts`
    - :371 "immediately injects persisted loaded skills…"
    - :416 "reinjects cached loaded skills on later turns even after pending state is acknowledged"(본문 `toContain` 단언)
    - :484 스킬 제외 설정 시 해당 첨부가 빠짐
  - `src/browser/utils/messages/modelMessageTransform.test.ts:~2015-2046`: 주입 텍스트가 `MAX_POST_COMPACTION_INJECTION_CHARS` 이하이고 "truncated" 표기를 포함함
  - `src/node/services/agentSkills/loadedSkillSnapshots.test.ts:164` (dedupe·최신 순서)
  - `src/node/services/agentSession.agentSkillSnapshot.test.ts:277` (압축 재주입본에 skill dir 유지)
- **알려진 실패**:
  - https://github.com/coder/xum/issues/6704 (재주입 시 skill dir 유실, closed)
  - https://github.com/coder/xum/issues/6462 (closed)
  - https://github.com/coder/xum/issues/6854 (closed)
  - https://github.com/coder/xum/issues/6353 (압축 trim 관련 리뷰 미결)
  - https://github.com/coder/xum/issues/6424 (paths 파싱 후속)
- **라이선스**: AGPL-3.0
- **고정 sha**: `1cf59ad172d28b57083fc70e0251364ab3fad5b4`
- **우리 제약 아래 채택 가능성**: 설계 아이디어만 가능(AGPL이라 코드 복사는 불가)
  - 다음 아이디어는 그대로 쓸 만하다:
    - "포인터는 append-only 도구 결과에 영속화한다(prompt 캐시 친화)"
    - "압축 뒤 해시된 스냅샷을 다시 주입한다"
    - "명시적 truncation 표기와 생략 카운트를 남긴다"
  - 결함 ① 11번째 이후 스킬이 `slice(-10)`로 조용히 빠진다(기록 없음).
  - 결함 ② synthetic 메시지 id에 `Date.now()`가 쓰인다. 시계 의존이다.
  - 결함 ③ 경로 선택의 결과는 포인터뿐이다. 본문 로드는 모델 판단(agent_skill_read)이다.
- **증거 수준**: 코드 확인

### 4. edxeth/pi-better-skills — pi 확장(신규, pi 코어 아님)
- **해결하는 문제**: 1◎ 2◎ 3◎ (4△ 5×)
- **메커니즘**:
  - `tool_result` 훅에서 동작한다. 어떤 도구든 입력에서 경로 후보를 결정적으로 추출한다(상한: 깊이 2, 후보 16, 스캔 64 KiB). 디스크에 존재하는 경로만 남긴다.
  - 그 경로가 스킬 `globs`에 맞고 아직 "residency"(전사에 이미 있음)가 아니면, 본문을 그 도구 결과의 content 앞에 붙인다(prepend).
  - residency는 세션 컨텍스트를 다시 구성해서 판정한다(reconcile). 전사 안에서 `<skill …>` 앵커와 본문 라인 연속 일치를 찾는다.
  - `session_compact`·재개·tree 이동 시 다시 reconcile한다. 요약으로 본문이 빠졌으면 다음 매칭 도구 결과에 다시 주입한다.
  - `skill-load-evidence.ts`는 "도구 출력에 SKILL.md 라인이 3줄·40자 이상 연속으로 존재"를 로드 증거로 본다. 출력 바이트를 관측하는 방식이고, 모델 자기 신고가 아니다.
  - `payload-system-slots.ts`는 provider별 wire payload에서 system 텍스트 위치를 기계적으로 열거한다. 이 표는 의도적인 provider 결합이다.
- **file:line 체인**:
  - `src/index.ts:716-735` (`pi.on("tool_result")` → `residency.reconcile` → `delivery.buildDeliveryPlan` → `applyDeliveryPlan`)
  - → `src/skill-delivery.ts:200-252` (Phase 2: `extractPathCandidates` → `matchesGlobs`, residency 확인)
  - → `:309-345` (reservation commit, 본문 prepend)
  - → `src/skill-residency.ts:56-140` (`reconcile`)
  - 압축 시 재구성: `src/index.ts:552-558` (`session_compact` → `residency.reconcile(ctx, true)`)
  - `src/tool-paths.ts:32-42` (추출 상한)
  - `src/skill-load-evidence.ts:17-20` (증거 임계값)
- **테스트** (`tests/glob-injection.test.ts`):
  - :179-256 임의 도구의 경로 키·명령 문자열·write 경로로 주입됨
  - :257 세션당 1회만 주입
  - :280-371 하위 핸들러가 잘라내거나 error로 표시하면 reservation 해제, truncated read는 resident로 보지 않음
  - :388 "re-injects after compaction summarizes the body out of context" (실제 `appendCompaction` 후 재주입 단언)
  - :412 본문이 남는 압축이면 재주입하지 않음
  - :567 재개된 세션에서 residency 복원
  - :594 tree 이동 후 복원
  - 그 외: `tests/full-first-skill-read.test.ts`, `tests/pi-docs-payload-wire.test.ts`(payload 슬롯)
- **알려진 실패**: https://github.com/edxeth/pi-better-skills/issues/6 (closed, 경로 섀도잉). 이슈 수가 적다(별 21개).
- **라이선스**: ISC (package.json 기준, LICENSE 파일 없음)
- **고정 sha**: `447a0ca98e3131d50106736816d22fbca617a1f5`
- **우리 제약 아래 채택 가능성**: 높음(계약 테스트 시나리오 차용)
  - 압축·재개·분기 재구성 시나리오가 우리 "retention observed|unknown" 테스트의 직접 원형이 된다.
  - 결함 ① residency 판정은 전사 텍스트를 휴리스틱 앵커로 매칭한다. ledger fact가 아니다.
  - 결함 ② 재주입은 다음 매칭 도구 결과가 올 때만 일어난다(선제적이지 않다).
  - 결함 ③ 본문 바이트 예산이 없다(동적 출력 50,000자 컷만 있음).
- **증거 수준**: 코드 확인

### 5. QwenLM/qwen-code — Gemini CLI 포크(이 기능은 신규 코드)
- **해결하는 문제**: 1◎ 2◎ (3× 5×)
- **메커니즘**:
  - 규칙: `.qwen/rules/*.md`에 `paths:`가 있으면 조건부 규칙이다. 도구 입력 경로와 결과 경로가 picomatch로 맞으면 규칙 본문을 그 도구 응답 끝에 `<system-reminder>`로 붙인다. 세션당 1회다.
  - 스킬: `paths:` 스킬은 도구가 맞는 파일을 건드리기 전까지 목록에서 빠져 있다가 활성화된다. 활성화되면 이름과 설명만 알린다. 본문은 모델이 SkillTool로 연다.
  - 첨부 순서가 모델용 truncation 뒤로 고정돼 있다. 메타데이터가 잘리지 않게 하려는 것이다.
- **file:line 체인**:
  - `packages/core/src/config/rulesDiscovery.ts:241-297` (`ConditionalRulesRegistry.matchAndConsume`, `injected` Set)
  - → `packages/core/src/core/coreToolScheduler.ts:6810-6848` (후보 경로 → `matchAndConsume`)
  - → `:6918-6921` (`reminderEnvelope`) → 이후 truncation 뒤에 붙임
  - 스킬: `packages/core/src/skills/skill-activation.ts:80-159` → `skills/skill-manager.ts:609` → `coreToolScheduler.ts:6860-6914`
  - 압축 서비스(`services/chatCompressionService.ts`, `services/postCompactAttachments.ts:27-59`)에는 규칙·스킬 복원이 없다. 파일 5개·50k 토큰만 복원한다.
- **테스트**:
  - `packages/core/src/config/rulesDiscovery.test.ts:399-412` (매칭 시 포맷된 내용 반환, 1회만 주입)
  - :169-205 baseline과 conditional 분리
  - `packages/core/src/skills/skill-activation.test.ts`
- **알려진 실패**:
  - https://github.com/QwenLM/qwen-code/issues/13259 ("path-conditional rules are never re-injected once their reminder is evicted from context" — 우리 문제 3의 실패 사례 그 자체)
  - https://github.com/QwenLM/qwen-code/issues/6762 (스킬 컨텍스트 수명 관리 요청)
- **라이선스**: Apache-2.0
- **고정 sha**: `e77f73e9734f1090bd3c62c2436e6d6ea58d4e8b`
- **우리 제약 아래 채택 가능성**: 중간
  - 선택과 전달 패턴(도구 결과 봉투에 붙이기)은 좋다.
  - "consumed Set은 세션 수명이고 압축을 모른다"는 반면교사다.
- **증거 수준**: 코드 확인

### 6. continuedev/continue (태그 `v2.1.0-vscode`) — VS Code/JetBrains 확장
- **해결하는 문제**: 1◎ 2◎ 3△ (4× 5×)
- **메커니즘**:
  - `getApplicableRules(userMessage, rules, contextItems, rulePolicies)`는 순수 함수다. 시계·env·네트워크를 읽지 않는다.
  - 선택 기준:
    - `globs`(부정 패턴 `!` 지원)
    - `regex`(파일 내용)
    - 규칙 파일 디렉터리 범위
    - `alwaysApply`
    - 정책 `off`가 최우선
  - 매 요청 system message를 다시 조립한다. 대화 요약이 있으면 그 뒤에 덧붙인다.
  - 적용된 규칙은 history item마다 `appliedRules`로 기록한다(`setAppliedRulesAtIndex`). 선택이 기록된다는 뜻이다.
- **file:line 체인**:
  - `core/llm/rules/getSystemMessageWithRules.ts:205-266` (`shouldApplyRule`)
  - → `:276-326` (`getApplicableRules`) → `:332-369` (system message 조립 + `appliedRules`)
  - → `gui/src/redux/util/constructMessages.ts:179-226` (마지막 user/tool 메시지와 그 이후 ctxItems를 입력으로, 요약 append :206-211, system 메시지 unshift)
  - → `gui/src/redux/thunks/streamNormalInput.ts:155-166` (`setAppliedRulesAtIndex`)
- **테스트**:
  - `core/llm/rules/getSystemMessageWithRules.vitest.ts` (:17-450 디렉터리·glob·policy·regex 조합)
  - `gui/src/redux/util/constructMessages.test.ts:557-713`: `messages[0].content`에 규칙이 들어감(전달 단언), 마지막 user 메시지 기준. 선택기는 mock이다.
  - `gui/src/redux/thunks/streamResponse.test.ts:212` (`setAppliedRulesAtIndex` 디스패치 단언)
  - 그 외: `alwaysApplyRules.vitest.ts`, `nestedDirectoryRules.vitest.ts`, `ruleColocation.vitest.ts`
- **알려진 실패**:
  - https://github.com/continuedev/continue/issues/12412 (prompts 폴더 md가 규칙으로 오인돼 누락)
  - https://github.com/continuedev/continue/issues/9548 (잘못된 rules에 대한 경고 부족)
  - https://github.com/continuedev/continue/issues/11671 (system prompt 조립 전면 리팩터 필요)
- **라이선스**: Apache-2.0
- **고정 sha**: `b238c1f11f26805f4387e10bab878b009f98e7a4` (태그 v2.1.0-vscode)
  - HEAD `5522c6f`에서는 저장소가 core/llm/rules 등 110개 파일로 축소됐고 GUI 호출자가 없다. 유지보수가 사실상 축소된 상태다.
- **우리 제약 아래 채택 가능성**: 높음(순수 함수 계약 테스트 원형)
  - 결함 ① 입력이 "마지막 user 메시지 이후의 컨텍스트"라서 규칙이 turn마다 들고 난다. 기록은 되지만 의도와 다를 수 있다.
  - 결함 ② 압축 뒤에는 요약 아래로 다시 조립될 뿐이다. 유지 테스트는 없다.
  - 결함 ③ 예산이 없다.
- **증거 수준**: 코드 확인

### 7. cline/cline (v3.89.2) — VS Code 확장
- **해결하는 문제**: 1△ 2◎ 3△ (4× 5×)
- **메커니즘**:
  - `.clinerules` frontmatter `paths:`는 picomatch로 평가한다.
    - `paths: []`는 아무것도 매칭하지 않는다(fail-closed).
    - 증거가 없으면 비활성이다.
    - YAML 오류 시에는 원문 포함으로 fail-open한다.
  - 후보 경로 출처는 네 가지다(최대 100개):
    - 마지막 user 텍스트의 경로 휴리스틱
    - **열린/보이는 에디터 탭**
    - 완료된 편집 도구 결과
    - 대기 중인 tool ask
  - 적용 규칙은 `say("conditional_rules_applied")` 메시지로 기록한다.
  - system prompt는 요청마다 다시 만든다.
  - 스킬은 모델이 호출하는 `use_skill`로만 연다.
- **file:line 체인** (v3.89.2):
  - `apps/vscode/src/core/context/instructions/user-instructions/RuleContextBuilder.ts:42-140`
  - → `core/task/index.ts:1896-1915` (`buildEvaluationContext` → `getGlobal/LocalClineRules`)
  - → `user-instructions/rule-helpers.ts:179-215` (`evaluateRuleConditionals`)
  - → `rule-conditionals.ts:42-106`
  - → `core/task/index.ts:1994-1997` (기록) → `:2000` (`getSystemPrompt`) → `core/prompts/system-prompt/components/user_instructions.ts:49-53`
  - → `core/task/index.ts:2024` (`this.api.createMessage(systemPrompt, …)`)
- **테스트**:
  - `__tests__/rule-conditionals.test.ts:6-71` (universal / fail-closed / 빈 컨텍스트 / glob 매칭 / 경로 추출)
  - `__tests__/rule-loading.test.ts:8,70,92` ("keeps activatedConditionalRules order stable")
  - `__tests__/RuleContextBuilder.test.ts`
- **알려진 실패**:
  - https://github.com/cline/cline/issues/13283 ("CLI: … paths: frontmatter never gates rules (VS Code parity gaps)" — host별로 판정이 달라지는 실례)
  - https://github.com/cline/cline/issues/14600 (모노레포 중첩 규칙 미발견)
  - https://github.com/cline/cline/issues/13251
- **라이선스**: Apache-2.0
- **고정 sha**: `e1bdeeff68e95734901c7a4b3a31753bae54a634` (v3.89.2)
  - HEAD `5b454165353ac1edc9a7db0ff416739044985908`(v4 SDK 이전 후)에서는 `rule-conditionals.ts`와 그 테스트만 남았고 호출자가 0이다. 고아 코드가 됐다.
- **우리 제약 아래 채택 가능성**: 낮음~중간
  - 선택 입력에 에디터 탭이 들어간다. 즉 host 상태다. "host 종류에 따라 판정이 달라지지 않는다"는 제약을 정면으로 어긴다(#13283이 그 결과다).
  - fail-closed/fail-open 정책 테스트는 참고할 만하다.
- **증거 수준**: 코드 확인

### 8. microsoft/vscode (Copilot Chat 내장, `extensions/copilot` 포함)
- **해결하는 문제**: 1△ 2△ 5△ (3△ 4×)
- **메커니즘**:
  - `*.instructions.md`의 `applyTo`(쉼표 glob)와 `.claude/rules`의 `paths`를 **첨부된 파일 집합**(`context.files`)에 대해 매칭한다. 맞으면 instruction 변수로 추가한다.
  - 적용·스킵 사유는 `debugInfo.debugDetails`와 `instructionsCollected` 텔레메트리에 남는다.
  - 스킬은 모델이 호출한다. 다만 카탈로그에 예산이 있다:
    - 설명 15,000자를 넘으면 이름만 나열한다(5,000자 상한).
    - 그래도 넘치면 "… and N more"를 붙인다(명시적 overflow).
  - Copilot 쪽 `CustomInstructions` TSX가 instruction 파일 본문을 prompt에 넣는다. prompt-tsx 우선순위 기반 pruning이 일반 예산으로 작동한다.
- **file:line 체인**:
  - `src/vs/workbench/contrib/chat/common/chatService/chatServiceImpl.ts:1984` (`computer.collect(variableSet)`)
  - → `src/vs/workbench/contrib/chat/common/promptSyntax/computeAutomaticInstructions.ts:103-131` → `:193-244` (`addApplyingInstructions`) → `:303-335` (`_matches`) → `:477-491` (카탈로그 예산)
  - → `extensions/copilot/src/platform/promptFiles/node/automaticInstructionsCollector.ts:500-537` (예산·생략 표기)
  - → `extensions/copilot/src/extension/prompts/node/panel/customInstructions.tsx:106-122` (instruction 본문 → TextChunk)
- **테스트**:
  - `src/vs/workbench/contrib/chat/test/common/promptSyntax/computeAutomaticInstructions.test.ts:410-558` (`**` / 특정 패턴 / 쉼표 / 중복 방지 / 상대 glob), :939-1095 텔레메트리 카운트, :1226 `disableModelInvocation` 제외
  - `extensions/copilot/src/platform/promptFiles/test/node/automaticInstructionsCollector.spec.ts:153-207` (매칭), :619 (15,000자 설명 → truncated fallback 경로 단언)
- **알려진 실패**:
  - https://github.com/microsoft/vscode/issues/274918 (열린 에디터 파일이 첨부되지 않아 applyTo 미적용)
  - https://github.com/microsoft/vscode/issues/318701 (applyTo 변경이 재시작 전까지 반영 안 됨)
  - https://github.com/microsoft/vscode/issues/309471 (Copilot CLI가 `**` instruction 무시)
  - https://github.com/microsoft/vscode/issues/342924 (Local harness에서는 되고 Copilot harness·CLI에서는 안 됨 — host별 분기 실패)
- **라이선스**: MIT
- **고정 sha**: `56cd2a580a5668b8e6a9590a5c9e38243c30597d` (sparse checkout)
- **우리 제약 아래 채택 가능성**: 중간
  - 카탈로그 예산 + "N more" 표기, 그리고 skip 사유 기록은 차용할 수 있다.
  - 선택 입력이 "첨부 파일" UI 상태다. 본문 예산이 아니라 카탈로그 예산이다.
  - host harness별 차이가 이슈로 확인된다.
- **증거 수준**: 코드 확인

### 9. zed-industries/zed — Rust 에디터
- **해결하는 문제**: 5△ (1× 2△ 3× 4×)
- **메커니즘**:
  - 스킬 카탈로그(이름+설명)의 예산은 50 KiB다. 정렬 순서상 처음 넘친 지점부터 이후를 전부 버린다. 작은 것으로 빈칸을 채우지 않으므로 컷오프가 결정적이다.
  - 버린 스킬은 `SkillLoadingIssueKind::CatalogBudgetExceeded` 이슈로 UI에 통지한다(명시적 overflow).
  - SKILL.md가 100 KiB를 넘으면 로드를 거부한다.
  - `disable_model_invocation` 스킬은 카탈로그에서 뺀다.
  - 본문은 skill tool로 연다. 본문은 envelope로 감싸고, 태그 무력화를 거친다.
- **file:line 체인**:
  - `crates/agent/src/agent.rs:1324-1329` (파일 크기) → `:1417-1421` → `:4176-4215` (`select_catalog_skills`)
  - `crates/agent_skills/agent_skills.rs:47,50` (상수)
  - `crates/agent/src/tools/skill_tool.rs:46` (`render_skill_envelope`)
- **테스트**:
  - `crates/agent/src/agent.rs:7051` `test_select_catalog_skills_emits_issue_for_dropped_skills`
  - `:7128` `…_stops_packing_after_first_overflow`
  - `:7207` `…_excludes_hidden_skills_from_catalog`
  - `skill_tool.rs:310-780` (envelope / 태그 무력화 / disable_model_invocation 거부)
- **알려진 실패**:
  - https://github.com/zed-industries/zed/issues/61623 (존재하지 않는 스킬 호출 루프)
  - https://github.com/zed-industries/zed/issues/58222 (원격에서 스킬 미검출)
- **라이선스**: GPL-3.0-or-later (해당 crate)
- **고정 sha**: `8a47b3510959f5daba5c8b45bc3d04d68c5bd551`
- **우리 제약 아래 채택 가능성**: 아이디어만 가능(GPL)
  - "첫 overflow 이후 packing 중단 → 결정적 컷 + 이슈 기록"은 우리 10,000 B 채널 상한의 overflow 처리 규칙으로 바로 쓸 수 있다.
- **증거 수준**: 코드 확인

### 10. charmbracelet/crush — Go TUI
- **해결하는 문제**: 2△ (관측) (1× 3× 4△ 5×)
- **메커니즘**:
  - 스킬은 모델이 View 도구로 SKILL.md를 읽어 연다.
  - `skills.Tracker`는 View 도구가 실제로 읽은 활성 스킬만 `MarkLoaded` 한다. override된 builtin은 오귀속을 막기 위해 표시하지 않는다.
  - turn 끝에 `logTurnSkillUsage`로 이번 turn에 새로 로드된 스킬을 기록한다.
  - 도구 실행 레벨의 관측이고, 모델 자기 신고가 아니다.
- **file:line 체인**:
  - `internal/agent/coordinator.go:216` (`NewTracker`) → `:940` (`NewViewTool(…, skillTracker, …)`)
  - → `internal/agent/tools/view.go:94-108` → `internal/skills/tracker.go:36-46`
  - → `coordinator.go:421-423` (turn 로그)
  - 카탈로그: `coordinator.go:1897` (`ToPromptXML`)
- **테스트**: `internal/skills/tracker_test.go:9-83` (비활성·override 스킬은 표시 안 됨)
- **알려진 실패**:
  - https://github.com/charmbracelet/crush/issues/3366 (`skills_paths` 무시)
  - https://github.com/charmbracelet/crush/issues/3331 (중첩 메타데이터 스킬 조용히 드롭)
- **라이선스**: FSL-1.1-MIT (2년 뒤 MIT, 현재는 OSI 아님)
- **고정 sha**: `3b1f8604f0027cf5fa47f29a27655ef1aeed8d8f`
- **우리 제약 아래 채택 가능성**: 낮음. "도구가 실제로 반환한 것만 loaded로 본다"는 원칙 하나만 참고할 만하다.
- **증거 수준**: 코드 확인

### 11. RooCodeInc/Roo-Code — VS Code 확장 (**2026-05 archived**)
- **해결하는 문제**: 1△ (phase=mode) 2◎ (3△ 4× 5×)
- **메커니즘**:
  - `.roo/rules-{mode}/`의 규칙 본문을 현재 mode에 따라 결정적으로 system prompt에 넣는다. 대체 경로는 `.roorules-{mode}`, `.clinerules-{mode}`다.
  - 스킬은 `modeSlugs`로 카탈로그만 걸러낸다. 본문은 모델이 skill 도구로 연다. prompt에 "mandatory_skill_check"라는 산문 지시가 있다.
- **file:line 체인**:
  - `src/core/prompts/sections/custom-instructions.ts:382-424`
  - → `src/core/prompts/system.ts:79,103`
  - → `src/core/task/Task.ts:3633` (`getSystemPrompt`) → `:4167` (`api.createMessage`)
  - 스킬: `src/services/skills/SkillsManager.ts:144-190`, `src/core/prompts/sections/skills.ts:22-80`
- **테스트**:
  - `src/core/prompts/sections/__tests__/custom-instructions.spec.ts:995-1131` (rules-{mode} 우선순위·대체 경로)
  - `src/services/skills/__tests__/SkillsManager.spec.ts:831,977` (mode 필터, 다른 mode에서 제외)
- **알려진 실패**: archived 상태. 관련 이슈 미발견.
- **라이선스**: Apache-2.0
- **고정 sha**: `b867ec9145750d0ae1ff7f02d35406e9bf2a0b16`
- **우리 제약 아래 채택 가능성**: 낮음
  - "phase(mode) → 규칙 디렉터리" 매핑은 단순하고 결정적이지만, 저장소가 archived다.
- **증거 수준**: 코드 확인

### 12. nadiwerk/trust-no-agent — Claude Code/Codex 플러그인 (별 1개)
- **해결하는 문제**: 3△ 5△ (1△ 4△)
- **메커니즘**:
  - `SessionStart`·`PostCompact` 훅이 "discipline floor"를 `additionalContext`로 다시 주입한다. floor는 Iron Laws와 MANDATORY 절이다.
  - `composeFloor`는 canonical을 먼저 원문 그대로 넣고, overlay는 4000자 예산의 남은 공간만 채운다. 정렬은 anchor, name 순서로 결정적이다. 넘친 항목은 `omitted` 목록으로 반환한다.
  - `mandatory-gate.mjs`는 키워드 순수 함수다. 프롬프트에서 도메인을 감지하면 LOAD 지시만 주입한다(본문은 없음).
  - `record-test-evidence.mjs`는 테스트 러너 출력(서명·pass 수·실패 0)을 직접 확인한 경우에만 증거를 쓴다. `--pass` 플래그는 없다.
- **file:line 체인**:
  - `plugin/hooks/hooks.json` (SessionStart/PostCompact/UserPromptSubmit)
  - → `plugin/scripts/gate-hook.mjs:136-160` (`composeFloor(budget:4000)`) → `:261-262` (`additionalContext`) → `:351-352`
  - `plugin/scripts/floor-composer.mjs:22-50`
- **테스트**:
  - `scripts/floor-composer.test.mjs` (D1 예산 이내, D2 omitted 카운트, D3 canonical 생존, E1 입력 순서와 무관하게 바이트 동일)
  - `scripts/gate-hook.test.mjs`
  - `scripts/reinject.test.mjs`
- **알려진 실패**: 이슈 없음. 코드 주석에 실측이 있다: "Claude Code 2.1.305 PostToolUse 0x", "Codex PostToolUse 미실행" — host 훅 미전달 문제.
- **라이선스**: MIT
- **고정 sha**: `5709a2a37ebcb2729a678e96a775725b680b0927`
- **우리 제약 아래 채택 가능성**: 중간(테스트 아이디어)
  - 우리 "hook 채널당 ~10,000 B 상한 + overflow 명시"와 가장 비슷한 모양이다.
  - 문자 단위이고(바이트 아님), canonical 자체는 예산 밖이다.
  - 성숙도가 매우 낮다.
- **증거 수준**: 코드 확인

### 13. ruvnet/claude-flow (ruflo) `@claude-flow/guidance`
- **해결하는 문제**: 1△ (5△는 개수만)
- **메커니즘**:
  - `ShardRetriever.retrieve`: regex로 intent를 분류하고, embedding top-K(`maxShards`=5)를 고르고, 모순 검사를 한다.
  - 결정성은 test-only `HashEmbeddingProvider`를 쓸 때뿐이다. 실 embedding을 쓰면 비결정이다.
  - PreToolUse `additionalContext`는 파일명 regex 기반의 하드코딩 문장이고, reasoningbank 패턴(유사도 기반)과 섞인다.
- **file:line**:
  - `v3/@claude-flow/guidance/src/retriever.ts:90-146` (해시 embedding, "test-only" 명시), `:313-377`
  - `v3/@claude-flow/hooks/src/reasoningbank/guidance-provider.ts:147-213`
- **테스트**: `v3/@claude-flow/guidance/tests/retriever.test.ts:49-163` (intent 분류, `maxShards` 준수)
- **알려진 실패**: 미조사
- **라이선스**: MIT
- **고정 sha**: `5f3dacc54b7279e39b172d6027d7989791448e2e`
- **우리 제약 아래 채택 가능성**: 낮음. 유사도 기반이고 메모리 엔진에 결합돼 있어 금지 영역이다.
- **증거 수준**: 코드 확인(전달 경로는 미확인)

### 14. 기타 (조사했으나 해당 없음)
- **Kilo-Org/kilocode** `ea126204567a1817ca55a3c979b77fa5d1cdcf2a` (MIT)
  - OpenCode 포크다. `packages/opencode/src/session/compaction.ts:43 PRUNE_PROTECTED_TOOLS = ["skill"]`는 OpenCode에서 물려받은 것이다. 신규 증거는 없다.
- **yetone/avante.nvim** `f89fdf0398877a6f033ce8ae7786278e0a98e0b6` (Apache-2.0)
  - mode별 `.avanterules` 템플릿만 있다. 경로·스킬 선택 메커니즘은 없다.
- **plandex-ai/plandex** `e2d772072efadbe41d2946d97d79be55532dbab5` (MIT)
  - 스킬·규칙 경로 조건 코드가 없다.
- **Amp**: 소스 비공개라 조사 불가.

---

## B. 문제별 최강 후보와 그 후보도 못 푸는 것

### 1. 선택 (모델 판단 없이 결정적으로 선택하고 기록)
- **최강 후보**: Continue v2.1.0 `getApplicableRules`
  - 순수 함수다.
  - policy `off`가 최우선이다.
  - 선택 결과를 history item마다 `appliedRules`로 기록한다.
- **Rust 구조로 가장 가까운 후보**: goose `prompt_parts`. 요청마다 대화 로그를 투영한다.
- **경로 범위 스킬 본문을 자동 주입하는 유일한 후보**: pi-better-skills.
- **그래도 못 푸는 것**:
  - 셋 다 입력이 "대화·첨부·도구 인자" 휴리스틱이다. append-only ledger fact(우리의 `evidence.tree.changed_paths[]`)가 아니다.
  - phase를 입력으로 쓰는 곳은 Roo(mode)뿐인데, Roo는 archived다.
  - 선택 기록이 "결정의 입력 → 출력" 쌍을 digest로 묶는 곳은 ECC receipt뿐이다. 그런데 ECC의 입력은 자유 텍스트이고, 애매하면 모델에게 제안을 받는다.

### 2. 전달 (본문이 실제 provider 요청에 들어감을 테스트로 단언)
- **최강 후보**: goose `prompt_skill_lifecycle.rs`. mock provider의 `api.calls()[i].system_contains(...)`로 **실제 요청 바이트**를 단언한다.
- **차선**:
  - Continue `constructMessages.test.ts` (`messages[0].content`)
  - ECC 런처 stdin 단언
  - pi-better-skills의 도구 결과 content 단언
- **그래도 못 푸는 것**:
  - goose에서 결정적으로 전달되는 것은 hints(AGENTS.md)뿐이다. SKILL.md 본문은 모델 호출에 의존한다.
  - provider wire payload(`system`/`messages`) 수준까지 단언하는 것은 pi-better-skills `pi-docs-payload-wire`(pi docs 대상) 정도다.
  - "제출 바이트를 spool에 관측하는(`render.submitted`)" 형태는 없다.

### 3. 유지 (압축·재개 이후 재주입 또는 손실 기록)
- **최강 후보**:
  - xum: 압축 뒤 해시 스냅샷을 즉시, 그리고 주기적으로 다시 주입한다. 상한과 truncation 표기가 있고, 테스트(:371, :416)가 있다.
  - pi-better-skills: 압축·재개·tree 이동 때 전사에서 residency를 다시 구성한다. 요약으로 사라진 본문만 다시 주입한다(테스트 :388, :412, :567, :594).
- **그래도 못 푸는 것**:
  - xum은 11번째 이후 스킬을 `slice(-10)`로 **조용히** 버린다.
  - pi-better-skills는 다음 매칭 도구 결과가 올 때까지 기다린다(선제 재주입이 아님).
  - 둘 다 "손실"을 ledger성 fact로 남기지 않는다.
  - goose는 탈락을 테스트로 고정만 하고 기록하지 않는다(#10330).
  - Qwen은 아예 재주입하지 않는다(#13259).

### 4. 준수 증거 (독립 판정자)
- **최강 후보**: 없음.
  - 가장 가까운 것은 ECC eval-harness의 숨은 검사(hidden check)다. task 결과를 별도 스크립트로 판정하고, agent가 심은 grader는 거부한다.
  - 하지만 이것은 **사후 오프라인 평가**다. 런타임에 규칙별 준수를 판정하지 않는다.
- **차선(전달 관측, 준수 판정은 아님)**:
  - Crush Tracker, pi-better-skills `skill-load-evidence`: 실제 도구 출력에 본문이 있었는지 관측한다.
  - trust-no-agent: 러너 출력을 확인한 경우에만 test 증거를 쓴다.
- **그래도 못 푸는 것**: "규칙 R을 지켰는가"를 diff·gate 결과로 판정하는 코드가 어느 후보에도 없다. 모두 "읽었다/로드했다"에서 멈춘다. ECC는 이 공백을 `nativeInvocation:'unobserved'`로 정직하게 표기한다.

### 5. 예산 (turn별 상한과 명시적 overflow 처리)
- **최강 후보**: ECC
  - 본문 **바이트** 합계 32000 B 상한이다.
  - 초과하면 오류 코드 `ECC_CONTEXT_BYTE_BUDGET`로 실패하고, 예산에 못 맞추는 후보는 미리 뺀다. 테스트 2건이 있다.
- **차선**:
  - xum: 압축 주입 80,000자, 스킬당 50,000자, truncation 표기와 생략 카운트.
  - Zed: 카탈로그 50 KiB, 첫 overflow에서 중단하는 결정적 컷, `CatalogBudgetExceeded` 이슈.
  - trust-no-agent: 훅 채널당 4000자, `omitted` 목록.
  - VS Code: 카탈로그 15,000/5,000자와 "N more".
- **그래도 못 푸는 것**:
  - "turn당 · hook 채널당 동시 상주 본문 바이트"를 상한으로 거는 곳이 없다.
  - ECC는 런치 1회 총량이고, xum은 압축 주입 1회 총량이다. trust-no-agent가 채널 단위로는 가장 가깝지만 문자 단위이고, canonical은 예산 밖이다.
  - 상주 중인 본문(이전 turn에 주입되어 아직 컨텍스트에 남은 것)을 합산하는 후보는 없다.

---

## C. 테스트를 실행해 볼 상위 후보 (다음 단계)
1. **goose** (Rust, Apache-2.0)
   - 실행: `cargo test -p goose prompt_and_skill_lifecycle`, `hooks_lifecycle`, `compaction_lifecycle`
   - 이유: 우리 구현 언어와 같다. mock provider로 실제 요청을 단언하는 하네스(`tests/pipeline`)가 우리 guard 설계에 가장 직접 이식 가능하다. 압축 이후 탈락 동작을 실측해야 한다.
2. **ECC** (MIT, `node --test`)
   - 실행: `tests/lib/context-selection*.test.js`, `context-profile-launch.test.js`, `context-profile-eval.test.js`
   - 이유: receipt digest 바인딩, 오류 코드 예산 거부, 결정적 순서 단언이 우리 "선택 기록 + overflow 명시" 계약과 가장 가깝다. 의존성이 적다.
3. **pi-better-skills** (ISC, `bun test`, 대안 **xum**)
   - 실행: `tests/glob-injection.test.ts`
   - 이유: 압축·재개·분기 재구성 시나리오가 문제 3의 계약 테스트 원형이다. xum은 AGPL이고 저장소가 크다. 유지+예산 결합을 보려면 `agentSession.postCompactionAttachments.test.ts`, `modelMessageTransform.test.ts`만 골라서 돌린다.
