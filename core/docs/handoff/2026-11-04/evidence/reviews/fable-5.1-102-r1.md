# #102 적대적 리뷰 (Fable 5.1, 2026-11-03, 읽기 전용)

대상: chonamdoo/agentFlow#102. 대조 자료: 고정 체크아웃 `scratchpad/src/<name>/`, v2 `cfe5394`(main HEAD, 설계 `docs/design/agent-flow-v2-design.md`), `evals/skills/results/stage-p-2026-10-29/results.jsonl`. 외부 코드 실행 0, 저장소 수정 0.

표기: `코드 확인` = 고정 sha 파일을 읽음 / `데이터 확인` = results.jsonl·report.json을 직접 셈 / `미확인`.

---

## 1. 사실 주장 대조 (§2·§3·§4, 표본 24건)

| # | 절 | 주장 | 판정 | 근거 |
|---|---|---|---|---|
| 1 | §2 | OMP prune가 skill 보호, 요약 입력 tool result 2,000자 절단 | CONFIRMED (경로 오기) | `omp/packages/agent/src/compaction/pruning.ts:79` `protectedTools: ["skill", isSkillReadToolResult]`, `utils.ts:135` `TOOL_RESULT_MAX_CHARS = 2000`. 이슈의 경로 `agent/compaction/...`는 `packages/coding-agent/`가 아니라 `packages/agent/` 아래다 (코드 확인) |
| 2 | §2 | OMP 카탈로그 100자 preview / ≤160자 압축 | CONFIRMED | `skill-descriptions.ts:27,30` (코드 확인) |
| 3 | §2 | pi 설명 1,024자 초과 시 warning만 내고 로드 | CONFIRMED | `pi/.../core/skills.ts:14,122,315,329` "Still load the skill even with warnings" (코드 확인) |
| 4 | §2 | pstack 주기 재읽기는 `/loop` tick 지시 | CONFIRMED | `poteto-mode/playbooks/autopilot-full.md:22` "Each tick re-reads this playbook from trunk"; 다른 playbook 4개에도 유사 문구 (shipping·babysit·hillclimb·multi-phase-plan) → "2개에만"은 과소 (코드 확인) |
| 5 | §2 | OpenCode 중복 제거는 한 prompt 안에서만 | PARTIAL | `session/prompt.ts:62-66` `prepared` Map은 호출 지역 변수 → 한 입력 안 dedup은 확인. "turn 사이에는 하지 않는다"는 부정 증명이라 미확인 |
| 6 | §2 | OpenCode `<recent-context>` 스킬 본문 사본, tool 출력 1,250자 | CONFIRMED | `recent-text.ts:6,24-26,60-61` (코드 확인) |
| 7 | §2 | Gemini `truncateHistoryToBudget` 면제 없음 | CONFIRMED | `chatCompressionService.ts:364` 함수 시작, 파일 내 `activate_skill` 문자열 0건 (코드 확인) |
| 8 | §2 | Codex `MAX_SKILL_PROMPT_BYTES = 8_000`, 카탈로그 8,000은 문자 단위, 키 `allow_implicit_invocation` | CONFIRMED | `ext/skills/src/render.rs:23-25`, `skills/src/metadata.rs:55` (코드 확인) |
| 9 | §2 | Superpowers plugin은 bootstrap만 재주입, 20,000자 재부착은 host 동작 주석 | CONFIRMED | `hooks/session-start:41`; 20,000은 `RELEASE-NOTES.md:22,27`(테스트 `test-skill-size.sh` 20,000 B 실패) — "주석"이 아니라 릴리스 노트 (코드 확인) |
| 10 | §2 | v1 완료 강제는 자기신고 marker, `required_budget_bytes = 24_000`, 초과분 offered 강등 | CONFIRMED | `local_skills.py:472-482,519`, `skill_matching.py:61,213,223-245`. 단 v1 `_within_budget`은 **경계를 넘긴 문서를 넣고 멈춘다**(budget + 마지막 문서) — 이슈 B의 "첫 초과 지점부터 전부 포인터"와 정책이 다르고 v1은 그 이유(순위 역전 방지)를 적어 뒀다. B가 이 선례를 인용 없이 뒤집는다 (코드 확인) |
| 11 | §2 | Superpowers Pi `session_compact` 뒤 bootstrap user 메시지 | CONFIRMED | `.pi/extensions/superpowers.ts:27-29,34-55` (코드 확인) |
| 12 | §2 | Hermes 스택 호출 최대 5개 | CONFIRMED | `agent/skill_commands.py:859` `_MAX_STACKED_SKILLS = 5`, `:862-901` (코드 확인) |
| 13 | §2 | OpenHands condenser 뒤 재주입 공백 TODO | CONFIRMED | `local_conversation.py:1930-1932` "TODO(calvin): … so condenser can work" (코드 확인) |
| 14 | §2 | Codex OTel `codex.skill_invocation` | CONFIRMED | `otel/src/skill_invocation.rs:41-51` (코드 확인) |
| 15 | §2 | v2 리뷰어가 inject 파일을 읽지 않음 | CONFIRMED | `crates/af-cli/src/review.rs:852-855` `skill-{name}.md`만 읽음 (코드 확인) |
| 16 | §2 | Codex 리뷰어도 `guaranteed`·`system_append`·`argv` | CONFIRMED | `review.rs:978`, `af-review/src/launch.rs:111-151`(codex는 `ask`만) (코드 확인) |
| 17 | §2 | `bounded_render`가 host 무관하게 `Host::Claude` 10,000 B 적용 | CONFIRMED | `hook.rs:1155` (코드 확인) |
| 18 | §3 | Continue `getApplicableRules` 순수 함수, 입력은 메시지·첨부 | CONFIRMED | `continue-v2/core/llm/rules/getSystemMessageWithRules.ts:276-285` (코드 확인). "HEAD에서는 호출자가 사라졌다"는 **WRONG**: `continue/core/llm/rules/getSystemMessageWithRules.ts:348`에서 `appliedRules = getApplicableRules(...)` 호출이 있다 (코드 확인) |
| 19 | §3 | goose mock provider `system_contains` 단언 | CONFIRMED | `prompt_skill_lifecycle.rs:27-38`, `dummy_api.rs:186` (코드 확인) |
| 20 | §3 | pi-better-skills 압축 뒤 재주입 테스트 | CONFIRMED | `tests/glob-injection.test.ts:388,412` (코드 확인) |
| 21 | §3 | xum 11번째 이후 조용히 폐기 | CONFIRMED | `loadedSkillSnapshots.ts:289` `slice(-MAX_POST_COMPACTION_LOADED_SKILLS)` (코드 확인) |
| 22 | §3 | ECC 32000 B, `ECC_CONTEXT_BYTE_BUDGET` | CONFIRMED | `context-selection.js:11,273` (코드 확인) |
| 23 | §4 | Cody 넘친 항목을 `ignored`에 사유와 함께 | PARTIAL | `cody/vscode/src/prompt-builder/index.ts:269-273` `ignored.push`·`limitReached`는 확인. "사유"는 `isTooLargeReason`(:266)으로 분기마다 다르고, 예산 초과 분기에는 reason이 별도로 붙지 않는다 (코드 확인) |
| 24 | §4 | ESLint `!` 순서 의존 이슈, semgrep #7765, Aider 15% | PARTIAL | Aider `repomap.py:690` `ok_err = 0.15` 확인. ESLint/semgrep의 **이슈 번호**는 체크아웃에 없어 미확인(저장소 밖 주장) |

소계: CONFIRMED 20 / PARTIAL 3 / WRONG 1(Continue HEAD 호출자). §2의 "WRONG 0" 자체는 #100·#101 주장에 대한 것이라 유지되지만, §3 표의 Continue 행 "HEAD에서는 호출자가 사라졌다"는 틀렸다.

---

## 2. Stage P 발견(§5) 재계산 (데이터 확인)

`results.jsonl` 130행을 직접 셌다.

| stratum·arm | `extra.af.scopes` | n |
|---|---|---|
| S1 on | `["full"]` | 10 |
| S2 on | `["suffix"]` | **10/10** |
| S2 pointer(emulated) | `["full"]` | 10 |
| S3 on | `["full"]` | 10 (`render.submitted` 4–9, `session.generation` 3·6) |
| S4 on | `["full"]` | 10 |

S2 규칙 준수: on 40/40, pointer 39/40, native 39/40, off 27/40. 이슈의 숫자는 맞다.

**`scope: suffix`의 뜻** (`crates/af-cli/src/hook.rs:1147-1196`, 설계 §33.13 "처분" 항목): hook 출력 = `<<<af render-pointer <path> <digest> <bytes>>>>` 한 줄 + "read it in full before you work" + **가변 suffix 전문**(S1–S7: criteria·write_scope·verify). 안정 prefix(P1 entry 규칙·P2 노드 prompt·P3 스킬 본문·P4 SPEC baseline)는 **통째로** 파일로 빠진다. 즉 S2 on에서 모델의 `additionalContext`에는 스킬의 이름·설명조차 없다.

**pointer arm**(`evals/skills/harness/runner.py:82`, 설계 §17): SKILL.md를 frontmatter + description + "full rules are in `<reference>/SKILL.md`" 한 줄로 바꿔 attach → render가 작아 `full`로 제출. 즉 P1–P4와 스킬 설명은 인라인, 본문만 포인터.

판정:
- "사실상 포인터 대 포인터"는 **대체로 맞다**(두 arm 모두 스킬 본문은 파일 읽기 의존). 다만 정확히는 "전부 파일(prefix 전체 포인터) vs 설명 인라인 + 본문 포인터"라 대칭이 아니다. on-S2는 pointer arm보다 **더 적게** 인라인으로 받았다. 이 비대칭을 이슈는 적지 않았다.
- "긴 스킬 본문 인라인 효과는 한 번도 측정되지 않았다"는 맞다(S1·S3·S4는 짧은 스킬, S5 13 KiB도 설계 §17 690행에 `scope: suffix`로 기록).
- **"새로 확인한 사실"은 과장이다.** 설계 §33.13 마지막 항목("C-skill 영향: S2 on arm은 … 스킬 본문이 파일 포인터로 전달된다")과 §17 S5 결과 줄이 Stage P 실행 전후에 이미 이것을 적었다. 새로운 것은 "README에 없다"와 "pointer 대 pointer 프레이밍"뿐이다. README에 `suffix` 언급이 0건인 것은 확인했다.
- 이슈가 빠뜨린 것: on-S2 10 run이 실제로 render 파일을 **읽었는지**는 어느 fact도 말하지 않는다(파일 읽기 관측 없음). 준수 40/40은 간접 증거일 뿐이다. "포인터 대 포인터"를 적으려면 "둘 다 읽기 여부 미관측"도 같이 적어야 한다.

---

## 3. 권고 B 검증

### 3.1 "모두 ledger fact라 INV-1·2를 만족" — PARTIAL
- `plan.validated.tasks[]`의 ledger 페이로드는 `{task_id, def_digest, unchanged_from_rev}`뿐이다(`crates/af-core/src/record.rs:376-381`). **`write_scope`는 ledger 레코드에 없고** bundle의 plan 파일(`plan.rs:341`)에 있으며 `def_digest`로 결속된다. render도 "write_scope: … (see the plan file below)"(`render.rs:1073`)로 파일을 가리킨다. 따라서 "plan `write_scope`는 ledger fact"는 "digest로 결속된 bundle artifact"로 고쳐 써야 한다. INV-1은 `next()`에 대한 불변식이고 render는 이미 bundle 파일을 읽으므로 **위반은 아니지만** 이슈의 근거 문장은 부정확하다.
- `evidence.tree.changed_paths[]`는 ledger fact가 맞다(`record.rs:819-830`). 기록 시점은 `lifecycle.rs:846-856`(`continue`/`status`가 ws tree를 관측해 새로우면 append)과 `verify.rs:357`. **첫 work render 시점에는 integration base 대비 diff가 없어 `changed_paths`가 비거나 레코드 자체가 없다**(render.rs:1254 "no commit observed"). 따라서 첫 work render의 B 입력은 `write_scope`(+phase)뿐이고, `changed_paths`는 rework 라운드부터 들어온다. 이슈가 단점에 적은 "다음 render 세대부터 반영"은 이 뜻이며, 실제로는 "첫 라운드엔 write_scope 글롭만"이다.

### 3.2 "`core-stage1`에는 plan 노드가 있으므로 1단계에서도 입력이 비지 않는다" — PARTIAL, 핵심 반례 있음
- plan 노드는 있다(`assets/compositions/core-stage1/1.yaml:11`). 그러나 **plan 노드 자체의 render**(Stage P on run마다 `render.emitted` 2건 = plan·work)에는 write_scope도 changed_paths도 없다. B의 입력은 phase뿐이라 plan 노드에 attach된 스킬은 전부 본문 후보가 되고, 10,000 B 문제는 plan render에서 그대로 남는다.
- 더 나쁘게, 설계 §17 697행의 Stage P smoke 처분은 "스킬이 `work`에만 붙어 **plan 단계에서 규칙을 보지 못했고 write_scope에 `errors.py`가 누락**"돼서 on arm을 `plan`·`work` 양쪽에 attach하기로 했다. 즉 **write_scope는 스킬을 본 모델이 만드는 출력**이다. B는 "write_scope로 스킬을 고른다"인데, 스킬을 못 본 plan이 write_scope를 좁게 쓰면 work에서 그 스킬이 본문에서 빠진다. 순환이다. deep-analogues.md:440의 "plan이 없는 경로에서는 입력이 빈다"는 틀린 게 아니라 "plan render 시점"에 정확히 들어맞는다.
- `write_scope`는 모델이 쓰는 자유 글롭이다. 모델이 `**`를 쓰면 B의 선택은 "전부"로 퇴화하고, 좁게 쓰면 필요한 스킬이 빠진다. B에는 이 퇴화에 대한 정책(예: 전개 경로 수 상한, `**` 처리)이 없다.

### 3.3 "host 무관" — CONFIRMED (선택 함수에 한해)
선택이 ledger+bundle의 순수 함수인 것은 맞다. 다만 **예산 상한 10,000 B 자체가 Claude 측정값**(`af-host/src/caps.rs`, `hook.rs:1155`가 host 무관하게 Claude 값을 적용)이라 "어느 스킬이 본문인가"는 Claude 상한에 좌우된다. 3단계 launcher에서는 `render.max_tokens`가 상한이므로 같은 ledger에서 host/단계에 따라 본문·포인터 분할이 달라진다. AGENTS.md "host 종류에 따라 완료·경계 판정이 달라지는 코드 경로를 두지 않는다"에 저촉되진 않지만(완료 판정 아님), `skill.selected` fact의 `selected[]/pointed[]`는 host 의존값이 된다. fact에 `budget_source: host_hook|launcher`를 넣지 않으면 재생 guard가 흔들린다.

### 3.4 treatment digest와 Stage C 동결 — CONFIRMED, 그러나 경로가 다르다
- manifest는 strict다: 모르는 키는 V28 `unsupported_manifest`로 `start` 거부(`af-decl/src/skills.rs:443`; `routing`·`skip_when`은 인식 키 목록 :439-440에 있음). `applies`를 넣으면 파서 변경 없이는 start 자체가 안 된다 — 이슈의 "af-decl 파서" 영향 범위는 맞다.
- T 입력 `skills_placements = [name, sha256(SKILL.md 본문), inject_digest, angle]`(`skillset.rs:228-236`)이고 `skill_rules_digest`는 **현재 `null`**(`start.rs:3317`). `applies`는 SKILL.md sha256에 들어가지 않으므로 **manifest 키 추가만으로는 T가 바뀌지 않는다.** T가 바뀌는 경로는 (a) `skill_rules_digest`를 채우거나 (b) render 출력 형식 변경으로 `render_format` 상수가 오르는 것이다. B는 render를 바꾸므로 (b)로 반드시 T가 바뀐다 → Stage C v2 동결(§17 "af·kit·스킬·하네스·reviewer 중 하나라도 바뀌면 이 Stage C는 끝난다")과 충돌한다는 결론은 맞다. 단 "`applies`가 digest 입력에 들어감"은 설계 변경을 전제로 한 말이지 현재 코드의 사실이 아니다.

---

## 4. "문제 4는 어느 후보도 풀지 않는다" — PARTIAL (프레이밍 비대칭)

- 좁은 뜻("규칙 R 준수를 diff·gate로 런타임 판정")으로는 반례를 못 찾았다. 확인.
- 그러나 v2의 verify/review gate도 **규칙별 판정이 아니다**. verify는 스택 gate(테스트·컴파일) 결과이고 review는 모델 리뷰어의 verdict다. 같은 잣대를 후보에 대면:
  - **trust-no-agent** (`README.md:12-24`): "done" 주장에 fresh verification evidence가 없으면 commit을 **기계적으로 거부**, test 증거 없는 비가역 동작 차단(`veto-hooks/`). → v2 verify gate와 같은 부류의 런타임 독립 판정이다.
  - **Moru** (`scripts/claude_pretool_gate.py:9-10,855-880`): preflight 증거가 세션에 결속·신선하지 않으면 mutation 도구를 deny. 역시 런타임 fail-closed.
  - deep-harness.md:466-470은 trust-no-agent를 "차선"에 적었는데 이슈 §3 표는 "없음"만 남겼다.
- 따라서 정직한 문장은 "**규칙별** 준수 판정은 v2를 포함해 아무도 없고, 테스트 증거 기반 런타임 차단은 trust-no-agent·Moru·v2 셋이 같은 부류"다. "v2의 verify/review gate가 유일한 경로"는 비교 기준을 v2에만 유리하게 둔 결과다.

---

## 5. 검토되지 않은 더 싼 대안

| 안 | 변경 범위 | 장점 | 단점 |
|---|---|---|---|
| **D. 현상 유지 + 측정 보강** ("pointer + strong verify") | 코드 0. README 정정 + `render.submitted.scope` 필수 열 | S2에서 suffix(포인터) 준수 40/40, S5 13 KiB도 suffix로 33/42 ≈ native 34/42. **긴 스킬을 포인터로 줘도 손실이 관측되지 않았다.** B의 전제(본문 인라인이 더 낫다)가 아직 미검증이라 §7의 "뒤집을 관측"이 이미 절반 성립 | 읽기 여부 미관측. 20개 이상 attach 시 V27(8,000 est_tokens)에 걸리는 문제는 남는다 |
| **E. 노드·그래프 분할** (스킬이 많으면 work를 subgraph/여러 노드로 쪼개 노드당 attach 집합을 작게) | 코드 0(§10.4 custom composition으로 가능), treatment 변경은 composition 단위 | §10 그래프 모델이 이미 지원. 선택이 **사람이 선언한 노드 attach**라 B보다 더 결정적이고 설명 가능. `applies` 파서·새 fact 불필요 | 1단계 `core-stage1`은 `max_tasks: 1`이라 work 분할은 3단계 `core-v2`(fan_out)까지 기다려야 함. 노드 수가 늘면 render·왕복 비용 증가(Stage P on 비용 2–4×의 원인과 같은 축) |
| **F. V27 상한만 조정 + 전부 포인터** (`render.max_tokens` policy override는 이미 열거 키) | policy 값 1개 | 즉시 가능 | 포인터 arm의 읽기 미관측 문제 그대로 |

이슈 표의 C("현상 유지")는 "V27 거부 또는 전부 포인터"만 적고 **S2 실측이 바로 그 '전부 포인터'에서 100%였다**는 자기 데이터를 단점 근거로 쓰지 않았다. D/E는 B의 선행 조건(측정) 없이 가능하고 Stage C 동결과 충돌하지 않는다.

---

## 6. 누락 (실무자가 짚을 것)

1. **읽기 관측 부재**: `render.submitted.scope=suffix|pointer`일 때 모델이 render 파일을 읽었는지를 spool에 관측하는 fact가 없다(Moru는 transcript에서 read coverage를 대조, Crush는 loaded 표시). B 이전에 이것이 없으면 "포인터 손실"을 영영 못 센다.
2. **B의 예산 기준 불일치**: hook 상한은 **바이트**(10,000), V27은 **est_tokens**(8,000), ECC는 바이트, Codex 카탈로그는 문자. `skill.selected.budget_bytes`와 V27의 관계(둘 다 통과해야 함)를 정의하지 않았다.
3. **plan render 순환**(§3.2): B 입력이 plan 노드에서 빈다는 점을 "조사 에이전트가 틀렸다"로 처리한 것이 가장 큰 결함이다.
4. **write_scope 자유 글롭 퇴화**: `**` 한 줄이면 선택이 "전부"로 돌아간다. 전개 경로 상한(`paths[≤50]`)이 있으나 넘칠 때의 동작(전부 포인터? 거부?)이 없다.
5. **v1 선례 역전**: v1 `_within_budget`은 경계 문서를 넣고 멈추며 이유를 적었다(`skill_matching.py:227-231`). B는 반대 정책을 택하면서 이유를 비교하지 않았다.
6. **Continue HEAD 사실 오류**(§1 #18)와 **"새로 확인" 과장**(§2).
7. **리뷰어 경로**: B는 worker render만 말한다. 리뷰어는 inject도 안 읽는데(#101 4.1) `skill.selected`가 리뷰어에도 적용되는지, 리뷰어 상한(128 KiB 경고만, `review.rs:981`)은 다른지 없다.
8. **host 의존 예산**(§3.3): `selected[]/pointed[]`가 Claude 측정값 10,000에 묶이므로 fact에 `budget_source`가 없으면 재생 guard가 host 상수에 결합된다.

---

## 7. 종합 판정

- **§5**: 숫자 확인. 해석("포인터 대 포인터")은 대체로 타당하나 비대칭(on-S2는 설명조차 인라인 아님)과 "읽기 미관측"을 빠뜨렸고, "새로 확인"은 설계 §33.13·§17이 이미 적은 것이라 과장.
- **권고 B**: 전제 세 가지 중 "ledger fact"는 PARTIAL(write_scope는 bundle artifact), "1단계 입력 비지 않음"은 plan render에서 **틀림**(순환), "host 무관"은 선택 함수만 참. T 변경·동결 충돌 결론은 맞다. **지금 채택 불가**, 측정(인라인 vs 포인터 사전등록) 뒤 재검토.
- **가장 강한 반론**: B가 쓰려는 `write_scope`는 plan 노드에서 스킬을 본 모델이 만드는 출력이고, plan 노드 render에는 B의 입력이 없다. 즉 B는 자기 입력을 만드는 단계에서 작동하지 않는다. 그리고 Stage P S2(포인터로 40/40)·S5(suffix로 33/42 ≈ native)는 "앞쪽은 본문" 이득이 아직 0일 수 있음을 보여 §7의 기각 조건이 이미 절반 성립한다.
- **내 권고**: D(측정 보강: README 정정, scope 필수 열, render 파일 읽기 관측 fact) → 사전등록 "인라인 vs 포인터" 1축 실험(Stage C 종료 뒤) → 효과가 있으면 B 대신 E(노드 분할, 사람 선언) 우선, B는 3단계 `core-v2`(changed_paths가 task별로 생김)에서 재설계. 영향 범위: D는 evals/문서 + spool 관측 fact 1개(`next()` 입력 아님), E는 composition YAML만.
