## 0. 이 이슈의 위치

#100(로컬 실사용 계획·스킬 검증 범위)과 #101(스킬 전달 경로 비교·reviewer 경계)을 **이 이슈로 통합**한다. 두 이슈는 닫고, 원문과 리뷰 댓글은 그대로 보존한다. #98(다른 계정 run에서 본 결함 4건)은 별도로 열어 둔다.

최종안은 §6이다. §1–§5는 거기까지 이른 경위와 근거다. 증거 수준은 네 가지로 표시한다.
- `코드 확인`: 고정 sha의 코드를 읽음
- `데이터 확인`: 기록된 결과를 셈
- `실행 확인`: 실제로 실행해 봄
- `미확인`

## 1. 히스토리

| 순서 | 이슈 | 확정된 것 | 나중에 철회·정정된 것 |
|---|---|---|---|
| 1 | #98 | 다른 계정 run의 결함 4건을 v2 회귀 금지 항목으로 등록했다. 계약 문서 재고정 경로 부재, 텍스트 기반 policy 우회, 동시 실행 시 가짜 실패, 작업 중 편집이 테스트를 깨뜨림 | — |
| 2 | #100 | 스킬 측정 0회, team/project tier(영구 `custom`), 흡수된 12개는 이관 제외, 큰 참조 문서는 `files_available`로 분리, 테스트 앱 실사용은 `measured`로 세지 않음 | (a) "단일 run 동작"은 Python 스택에서만 참이었다. Node는 `undeclared_project_tool`로 거부됐고, `feat/1b-node-npm-ci`(`claude/friendly-maxwell-jg5b1z`)로 해소했다. (b) 노드당 24 KB 예산은 Claude hook 10,000 B와 모순이다. 1단계 host 세션에서는 포인터 모드가 된다. (c) "kit `candidate` 거부 미구현 = 설계 불일치"는 틀렸다. V15가 5단계로 명시한다. (d) 3단계 1–2주 일정은 근거가 없다. 하한으로 읽어야 한다. (e) "host 사본 구현 미확인"은 확인하지 않은 것이었다. `skill_export.rs`에 구현돼 있고, 항상 명시 호출 전용이다. |
| 3 | #101 | 전달 단계 분리 틀(발견→선택→로딩→배치→전달→유지→권한→효과), reviewer 결함 2건, 검증 묶음 A/B/C, §10 QA 확장 | (a) Codex hook 상한은 "미측정"이 아니다. **Claude의 10,000 B가 host와 무관하게 적용된다**(`hook.rs:1155`). (b) §10.3의 결과 구분은 v2 verify에 이미 전부 있다(`fail`·`unavailable`·`error(no_receipt)`·`fail(no_tests)`·flaky). (c) §10.2 QA 예시는 checkout 밖 산출물 규칙, 브라우저 읽기 범위, 증거 저장소가 없어 지금은 막힌다. (d) 기존 Stage P/C 측정치를 인용하지 않았다. |
| 4 | #102 r0 (이 이슈 초판) | 39개 저장소 코드 검증(§2–§4), Stage P S2가 전부 포인터 모드였다는 분석(§4), 안 B(attempt 시작 시 경로 기반 결정적 선택) 권고 | **Fable 5.1 적대적 리뷰로 안 B를 철회했다**(§5.3). Continue의 "HEAD에서 호출자 사라짐"은 틀렸다(`getSystemMessageWithRules.ts:348`). "문제 4를 푸는 후보 없음"은 비교 기준이 비대칭이었다. "새로 확인한 사실"은 과장이었다. 설계 §33.13·§17 S5에 `scope: suffix`가 이미 적혀 있고, 빠진 곳은 Stage P README뿐이다. |
| 5 | #102 r1 → r2 (GPT-6 Astra 적대적 리뷰) | B 철회는 "기본값으로 도입하지 않는다"는 의미에서 지지됐다. P1–P5의 방향도 유지 | (a) S2 on arm은 스킬 **이름**을 suffix S6로 받았다. r1의 "이름조차 못 받음"은 틀렸다. (b) `changed_paths`는 verify 뒤뿐 아니라 `continue`의 tree 관측 때도 기록된다. (c) "Stage C 동결과 무충돌"은 과장이었다. P1·P2는 모델 입력을 바꾸므로 새 treatment다. (d) §6.2의 8 KB는 hook 상한을 넘을 수 있다. 스킬 없는 work render가 이미 4,711 B다. (e) P4·P3(d)는 "연결만 하면 되는" 일이 아니라 설계가 필요하다. (f) Stage P 데이터는 동등성의 근거도 아니다. |
| 6 | #102 r2 → r3 (Fable 5.1 자체 적대적 재검토) | r2 전체 유지 | (a) §6.2의 "≈5 KB"도 추측이다. hook 여유는 run마다 달라지므로, 숫자 대신 **attach·check 시점에 계산하는 `W-HOOK`**으로 대체했다. (b) P1·P2에 guard와 원장 대조가 빠져 있었다 — 추가했다. (c) 항목 순서가 없었다 — 추가했다. (d) P2 등급 값을 읽는 곳을 확인해 명시했다(`status`·`skill list --run`·worker render S6뿐이고 `next()`·gate는 읽지 않음). |

## 2. #100·#101 주장 재검증 (코드 확인, 고정 sha 12개)

54건 중 WRONG 0건, 보정 8건이다. 각 저장소의 sha는 부록에 있다.

| 대상 | 보정 | 근거 |
|---|---|---|
| OMP | "압축에서 본문 무절단"은 틀렸다. prune·shake에서만 본문이 보호된다. 요약 compaction은 본문을 요약으로 대체하고, 요약 입력의 tool result를 2,000자로 자른다. 카탈로그 설명은 원문이 아니라 100자 preview 또는 모델이 압축한 ≤160자다 | `packages/agent/src/compaction/pruning.ts:79`, `utils.ts:135`; `skill-descriptions.ts:27-31,137` |
| pi | 설명 1,024자는 "제한"이 아니다. 넘어도 warning만 내고 그대로 로드한다 | `core/skills.ts:14,122,315,329` |
| pstack | "주기적 재읽기 지시"는 일반 지시가 아니다. playbook 2개의 `/loop` tick에만 있다 | `poteto-mode/playbooks/autopilot-full.md:22` |
| OpenCode | 명시 호출의 중복 제거는 한 prompt 입력 안에서만 한다 | `session/prompt.ts:62-66` |
| Gemini | `activate_skill` 출력의 masking 면제는 맞지만, `truncateHistoryToBudget`에는 면제가 없다 | `chatCompressionService.ts:364-430` |
| DeepAgents | 압축 뒤 tool 회수는 read anchor 경우만 테스트로 고정돼 있다 | `_skill_tools.py:288-290` |
| Codex | `MAX_SKILL_PROMPT_BYTES = 8_000`은 실재하지만, core host 경로에서는 agent-plugin 스킬만 자른다. 카탈로그의 8,000은 별도 상수이고 단위가 문자다. 명시 호출 정책 키는 `policy.allow_implicit_invocation`이다 | `ext/skills/src/render.rs:23-25`, `skills/src/metadata.rs:26,55` |
| Superpowers | 압축 뒤 20,000자 재부착은 plugin이 아니라 host(Claude Code)의 동작이다. 릴리스 노트에 적혀 있다 | `RELEASE-NOTES.md:22,27`, `hooks/session-start:41` |
| v1 | 읽기 기록이 완료 증거가 아니라는 것은 맞다. 실제 완료 강제는 **에이전트의 자기 신고 marker `skill-use-evidence`**다(v2가 금지한 방식). 필수 예산은 24,000 B이고, 초과분은 offered로 강등되며, **경계에 걸린 문서 하나는 넣고 멈춘다** | `core/local_skills.py:472-482,519-526`, `skill_matching.py:61,223-245` |

**v2 자체(`76653a0`)**: #101의 4.1·4.2는 결함이다.
- 4.1: reviewer가 inject 파일을 읽지 않는다(`review.rs:852-855`).
- 4.2: Codex reviewer도 `guaranteed`로 기록된다(`review.rs:978`, `af-review/src/launch.rs:111-151`).

이슈에 없던 주입 경로 18개 중 v2와 관련된 것:
- Superpowers의 Pi 확장은 `session_compact` 직후 bootstrap 스킬을 user 메시지로 다시 넣는다(`.pi/extensions/superpowers.ts:23-55`).
- Hermes는 `/a /b`처럼 스킬을 최대 5개까지 한 메시지에 묶어 넣는다(`agent/skill_commands.py:862-901`).
- OpenCode는 압축 뒤 `<recent-context>`에 스킬 본문 사본을 싣고, tool result 본문은 1,250자로 자른다(`session/recent-text.ts:24-26,60-61`).
- OpenHands는 condenser로 요약된 뒤에는 스킬을 다시 넣지 않는 공백이 있다(`local_conversation.py:1928-1940`).

## 3. 다섯 문제별 오픈소스 선례 (코드 확인, 후보 15 + 비교 9)

| 문제 | 최강 후보 | 기구 | 남는 공백 |
|---|---|---|---|
| 1 선택 | Continue (`b238c1f`, HEAD `5522c6f`에도 호출자 있음) | `getApplicableRules`가 순수 함수이고, 선택 결과를 `appliedRules`로 기록한다(`core/llm/rules/getSystemMessageWithRules.ts:276,348`) | 입력이 대화·첨부에서 뽑은 휴리스틱이다(ledger fact가 아님). phase를 입력으로 쓰는 곳은 archived된 Roo뿐이다 |
| 2 전달 | goose (`cfb67d7`, Rust) | mock provider가 받은 요청을 `system_contains`로 단언한다(`agents/state_machine/tests/prompt_skill_lifecycle.rs:27-38`) | 결정적으로 전달되는 것은 AGENTS.md hints뿐이고, SKILL.md는 모델 호출에 의존한다. 압축 뒤 탈락을 기록하지 않는다(#10330) |
| 3 유지 | pi-better-skills (`447a0ca`), xum (`1cf59ad`) | pi-better-skills는 압축·재개 때 transcript에서 residency를 다시 구성한다(`tests/glob-injection.test.ts:388,412`). xum은 해시 스냅샷을 다시 넣는다 | xum은 최신 10개만 보존하고 오래된 것은 조용히 버린다(`loadedSkillSnapshots.ts:289`). 손실을 fact로 기록하는 곳은 없다 |
| 4 준수 증거 | **규칙별 판정을 하는 후보는 없다.** 같은 부류(증거가 없으면 기계적으로 거부)로는 trust-no-agent(`veto-hooks/`)와 Moru(`claude_pretool_gate.py:855-880`)가 있고, v2 verify/review gate와 같은 급이다 | — | 어느 쪽도 "규칙 R을 지켰는가"를 diff나 gate 결과로 판정하지 않는다. v2도 마찬가지다 |
| 5 예산 | ECC (`b38be6a`) | 본문 바이트 합계 32000 B 상한, 초과하면 `ECC_CONTEXT_BYTE_BUDGET`으로 거부한다(`scripts/lib/context-selection.js:11,273`) | turn별·채널별로 컨텍스트에 **동시에 상주하는** 바이트를 상한으로 거는 곳은 어디에도 없다 |

에이전트 밖의 결정적 규칙 시스템(ESLint, semgrep, CODEOWNERS, Bazel, Aider, Continue, Cody)에서 얻은 교훈:
- 부정 패턴은 순서와 무관한 거부권으로 둔다. ESLint의 순서 의존 방식은 이슈를 낳았다(#18475·#19093, `미확인`).
- 선택 결과만이 아니라 선택·제외 근거를 기록한다.
- 순수 함수, 정확한 바이트 계산, 초과 0을 모두 만족하는 선례는 없다. Aider는 예산을 최대 15% 넘어도 채택하고, Cody는 예산 초과 분기에 사유를 남기지 않는다(`prompt-builder/index.ts:269-273`).

**후보 저장소의 테스트는 실행하지 않았다.** 외부 코드 실행이 세션 권한 정책에 막혔고, 우회하지 않았다.

## 4. 우리 run 데이터 (데이터 확인: `evals/skills/results/stage-p-2026-10-29/results.jsonl` 130행)

| stratum | on arm `render.submitted.scope` | 뜻 |
|---|---|---|
| S1·S3·S4 (30) | 전부 `full` | 본문 인라인 |
| **S2 긴 스킬 + inject (10)** | **전부 `suffix`** | `hook.rs:1147-1196`에 따르면 **안정 prefix 전체(P1 규칙·P2 prompt·P3 스킬 본문·P4 spec)를 파일로 빼고 가변 suffix만 인라인한다.** 스킬 **이름**은 suffix S6 메타데이터로 남는다(`render.rs:1341-1349`) |
| S2 pointer arm (10) | 전부 `full` | 하네스가 SKILL.md를 frontmatter + 포인터 한 줄로 바꿨다(`evals/skills/harness/runner.py:69`). 그래서 `full`은 **본문 인라인이 아니다** |
| S3 압축 1–2회 (10) | run 전체 제출 4–9회(압축 없는 run은 1–2회), 전부 `full` | hook 제출 단계의 재주입은 실제로 일어났다. provider 요청 도달은 `미확인` |

- S2 준수율: on 40/40, pointer 39/40, native 39/40, off 27/40. S5(설계 §17): suffix 33/42 ≈ native 34/42.
- **S2의 "on 대 pointer"는 둘 다 본문 비인라인이었다.** on은 규칙·본문의 인라인 노출이 pointer보다 작았지만, **모델이 받은 총량은 미확인**이다. 파일 읽기를 관측하지 않았기 때문이다. 이 사실은 설계 §33.13·§17에 `scope: suffix`로 적혀 있지만 Stage P README에는 없다.
- **긴 스킬 본문을 인라인했을 때의 효과는 아직 한 번도 측정되지 않았다.** 그리고 지금 데이터는 "인라인 ≈ 포인터"의 **동등성 근거도 아니다.** 규칙 판정 40개는 과제 10개에 묶인 군집 표본이고, native는 활성화 방식까지 다르다.

## 5. 적대적 리뷰 (Fable 5.1 독립 컨텍스트 + GPT-6 Astra `codex-cli 0.166.0`, `gpt-6-astra`, xhigh, read-only, session `01a1a3a6-d415-79c1-8bcf-5846c17a5b11`)

### 5.1 Fable 표본 24건 대조: CONFIRMED 20 / PARTIAL 3 / WRONG 1
- WRONG: Continue의 "HEAD에서 호출자 사라짐".
- PARTIAL: OMP 경로 오기(`packages/agent/`), OpenCode 중복 제거의 부정 증명 없음, Cody `ignored` 사유가 예산 초과 분기에는 없음.

### 5.2 Fable의 §4 판정
숫자는 맞다. "포인터 대 포인터"라는 해석도 대체로 타당하다. 다만 비대칭(on이 덜 받음)과 "둘 다 파일 읽기를 관측하지 않음"을 빠뜨렸다. 이 중 "덜 받음"은 §5.4에서 "인라인 노출이 작음, 총량은 미확인"으로 정정됐다.

### 5.3 안 B 철회 사유 (Fable)
1. **순환**: B의 입력인 `write_scope`는 plan 노드에서 스킬을 본 모델이 만든 출력이다. 그런데 plan 노드 render에는 B의 입력이 없다. 설계 §17 697행의 실측이 그 증거다. 스킬을 work에만 붙였더니 plan이 `errors.py`를 write_scope에서 빠뜨렸다.
2. **입력 정정**: `plan.validated.tasks[]`에는 `{task_id, def_digest}`만 있다(`record.rs:376-381`). `write_scope`는 digest로 결속된 plan 파일 바이트에 있다(`plan.rs:341`). INV-1 위반은 아니지만 "ledger fact"는 아니다. `evidence.tree.changed_paths`는 `continue`의 tree 관측(`lifecycle.rs:846-856`)과 verify가 기록한다. 하지만 **첫 work render 시점에는 커밋이 아직 없어 비어 있다**(`render.rs:1254`).
3. **전제 미검증**: §4 데이터는 인라인 이득이 0일 수도 있음을 이미 가리킨다. 원칙 6(측정 없이는 기본값이 아니다)에 따르면 B는 **측정 뒤**의 일이다.
4. **host 의존**: 선택 함수 자체는 host와 무관하다. 하지만 10,000 B 상한이 Claude 측정값이라 `selected/pointed` 결과는 host와 단계에 따라 달라진다.
5. 그 밖에: 예산 단위 불일치(hook 10,000 B vs V27 8,000 est_tokens), write_scope가 `**`로 퇴화했을 때의 정책 없음, reviewer 경로 미언급.

### 5.4 Astra 리뷰 (코드·데이터 확인, 핵심 3건은 직접 재확인)
- **판정**: §6을 일괄 채택하지 말고, 수정한 뒤 다시 검토하라. B의 즉시 도입 철회는 타당하다.
- **인용 11건**: CONFIRMED 8 / PARTIAL 2 / WRONG 1.
  - PARTIAL: xum은 **최신 10개를 보존**하고 오래된 것을 버린다(`loadedSkillSnapshots.ts:289`). S3의 4–9회는 압축 뒤 횟수가 아니라 run 전체 제출 횟수다.
  - WRONG: "S2 on은 스킬 이름조차 못 받음"(`render.rs:1345`).
- **순환 논증 반박**: Fable의 순환은 일반적인 불가능성 증명이 아니다. "plan에는 고정 attach → plan이 write_scope 작성 → work에서만 경로 선택"(**B′**)은 순방향이라 고리가 없다. 고리는 plan 자체에 선택을 적용할 때만 생긴다. 그리고 원칙 6은 기본값 승격을 막을 뿐, 실험 기구를 금지하지 않는다(`AGENTS.md:38`).
- **P1–P5 영향 범위 과소평가**: 아래 §6.1 표에 반영했다.
- **P3(d) 경고**: spool은 신뢰하지 않는 routing 데이터다(`interp.rs:676`). 모델의 "읽었다"는 문장이나 읽기 요청을 도달로 인정하면, 자기 신고를 관측으로 세탁하는 셈이다. 성공한 도구 결과의 digest·범위·절단 여부와 미관측을 구분해야 한다. 이것을 주의·이해·준수의 증거나 사전 차단 조건으로 올려서는 안 된다.
- **§6.2 수치**: 운용 가설이지 입증된 값이 아니다.
  - 스킬 없는 work golden render가 이미 4,711 B다(`tests/golden/render/work-attempt-1.md`). 그래서 8 KB attach는 hook 10,000 B를 넘는다.
  - 20×4 KB는 hook에 닿기 전에 V27로 거부된다.
  - 의존성 깊이 1 제한은 의존성의 **폭**을 제한하지 못한다.
- **§6.3 실험의 교란 요인**:
  - arm별 캐시 온도, 실행 순서, 가변 포인터 경로
  - 한 arm만 host 상한을 넘어 suffix로 내려가는 경우. 그러면 스킬뿐 아니라 제어 규칙 노출까지 달라진다.
  - native는 순수 전달 축의 비교군이 아니다.
  - 작은 스킬의 결과를 긴 스킬이나 20개 선택 문제로 일반화할 수 없다.
- **누락**: 참조 파일 내용 변경을 treatment에 결속하는 문제, 관측의 출처·세대별 귀속, 과제 단위 통계와 검정력.

## 6. 최종 제안 (r3 — Fable·Astra 반영 + 자체 재검토)

원칙: **측정이 없는 기구는 기본값으로 넣지 않는다.** 지금 하는 일은 기록 정정, 확인된 결함 수정, 측정 설계다.

Stage C v2는 동결 바이너리 `4cb0eb9`로 독립 실행 중이므로 main 개발은 가능하다. 다만 **모델 입력을 바꾸는 변경(P1·P2·표시 문구)은 새 treatment이므로, 진행 중인 Stage C에 투입하지 않는다**(설계 §10.6·§17 v2 8, 705행).

### 6.1 할 것

| # | 항목 | 시점 | 영향 범위(정정) | 장점 | 단점 |
|---|---|---|---|---|---|
| P3a·b | Stage P README 정정(S2는 on·pointer 모두 본문 비인라인, on은 인라인 노출이 더 작음, 총량은 미확인) + C-skill 보고에 run별 `render.submitted.scope`를 필수 열로 추가 | **지금** | 문서·보고 스크립트. 실행물 불변 | 기존 결과에 대한 오해 제거 | 결함 자체는 남음 |
| P5 | 예산 관계 문서화. V27 8,000 est_tokens ≈ 32,000 B는 **render 예산**, hook 10,000 B는 **전송 상한**이다. 서로 다른 상한이므로 **통합하지 않는다** | **지금** | 설계 §11·§33 문서만 | 선언과 실제의 오해 제거 | 없음 |
| P1 | reviewer에도 inject 동등 적용 | main에서 지금 진행, Stage C 투입 금지 | `review.rs` bundle 읽기, inject 무결성 검증, `render.emitted` 메타데이터, 예산 계수, reviewer render 형식(새 T). Decision 알고리즘은 그대로지만 **reviewer의 모델 입력이 바뀐다** | 기록(T·V24)과 실제 입력이 일치 | reviewer 입력 증가, 재측정 필요 |
| P2 | reviewer 전달 등급을 실제대로 기록 | main에서 지금 진행, Stage C 투입 금지 | `review.rs:978` + 설계 §8.3 reviewer 행. Codex는 `system_append`도 틀렸다(실제로는 파일 읽기 요청). Claude도 suffix는 파일 경로로 요청한다. 그래서 **prefix와 suffix의 보장을 따로** 기록한다 | 거짓 `guaranteed` 기록 제거 | 표시 문구 변경이 T 대상인지 확인 필요 |
| P3c | `af status`의 scope 표시는 **이미 있다**(`lifecycle.rs:1855`, `channel(scope)`). 문구만 고쳐서 `full`을 "본문 전달"로 읽지 않게 한다. pointer arm처럼 SKILL.md 자체가 포인터일 수 있기 때문이다 | 지금 | 표시 문구 | 오판 방지 | 작음 |
| P3d | render 파일 **읽기 관측** fact | **설계 먼저, 구현 보류** | adapter·수집기·fact 스키마. 성공한 도구 결과의 digest·읽은 범위·절단 여부만 인정하고, 모델 발화나 읽기 요청은 인정하지 않으며, 미관측은 `unknown`으로 둔다. `next()` 입력, 완료 증거, 사전 차단 조건 어느 것도 **되지 않는다** | 포인터로 전달된 본문의 실제 도달을 측정할 수 있음 | 잘못 설계하면 자기 신고를 세탁하게 됨 |
| P4 | manifest `files_available` | **설계 먼저, 구현 보류** | 파서 + 참조 파일 pin·복사·digest + verify 읽기 범위 접근 + render 배선 + **참조 내용 변경의 treatment 결속** | 큰 스킬을 규칙 본문과 참조 문서로 분리할 수 있음 | "연결만 하면 되는" 일이 아님 |

### 6.1a 추가(r3): attach·check 시점의 hook 여유 계산 — `W-HOOK` 경고

**영향 범위**
- 적용 위치: `af skill attach --dry-run`, `af skill check`, `start` 배너.
- 계산: `start`의 V27 계산(`start.rs:3104-3141`, prefix + suffix 하한)을 재사용해 `est_hook_bytes`를 낸다. 이를 host 상한(`af-host::caps`, Claude 10,000 B)과 비교해 **경고만** 낸다.
- 불변: 차단 0, Decision 불변, 레코드 타입 불변.
- host별 상한은 표시 전용이다(AGENTS.md: host 보고값은 관측·표시이지 gate 입력이 아니다).

| 대안 | 장점 | 단점 |
|---|---|---|
| **A. 계산해서 경고(채택)** | attach 시점에 "이 묶음은 1단계 Claude에서 포인터로 간다"를 미리 안다. 모델 호출 0, 결정적. §6.2의 숫자 추측이 사라진다 | suffix 하한은 하한이라 낙관적일 수 있다(실제 `scope`는 P3b로 사후 확인) |
| B. 숫자 규칙만 문서에(r2) | 코드 0 | run마다 달라지는 값을 상수로 적는 것이라 틀린다 |
| C. 초과 시 attach 거부 | 확실 | 사전 차단 규칙 추가 — AGENTS.md 금지. 3단계 launcher에서는 상한이 달라 거부가 틀려진다 |

### 6.1b 추가(r3): P1·P2의 guard와 원장

- **P1 guard(RED 먼저)**: worker와 reviewer가 같은 스킬 바이트 집합(본문 + inject, 순서, digest)을 받는지 `tests/test_review.py`에서 sentinel 2개짜리 fixture로 확인한다. inject가 손상되면 reviewer를 띄우기 전에 `bundle_invalid`가 나야 한다.
- **P1 원장**:
  - #180·#206·#232(review_evidence 스키마) — 유지
  - #25·#28·#30(독립 reviewer 2+) — 유지
  - 설계 §9 `evidence.review` 행에 "reviewer prefix = worker P3와 동일 집합"을 추가한다.
- **P2 guard**:
  - Claude reviewer: `render.emitted{delivery: guaranteed(prefix), offered(suffix)}`
  - Codex reviewer: `offered(prefix, suffix), channel: requested_file_read`
  - 실패·미지원 provider는 성공과 같은 메타데이터를 내지 않는다(#101 수용 기준).
- **P2가 닿는 곳**(코드 확인):
  - `delivery`를 읽는 곳은 `status` 카드(`lifecycle.rs:1852`), `skill list --run`(`skill_cmd.rs:873,913,1081`), worker render의 S6 줄(`render.rs:1348`, **worker 자신의** delivery)뿐이다. `next()`·gate는 읽지 않는다.
  - 따라서 reviewer의 `render.emitted` 값을 고쳐도 worker의 모델 입력은 바뀌지 않는다.
  - 설계 §8.3 reviewer 행을 먼저 고친다.

### 6.1c 추가(r3): 순서

| 순서 | 항목 | 이유 |
|---|---|---|
| 1 | P3a·b, P5 (문서) | 코드 0, 틀린 기록을 바로잡음 |
| 2 | 6.1a `W-HOOK` | 이후 실사용 smoke가 "본문/포인터"를 미리 알고 돈다 |
| 3 | P1 → P2 | 결함 수정. 새 treatment라 Stage C 종료 전까지 main에만 |
| 4 | 실사용 smoke(웹앱, npm ci 경로) | 1–3의 기록(`scope`, W-HOOK, rework 원인) 축적 |
| 5 | P3d·P4 설계 | smoke에서 포인터 도달 미관측이 실제 문제로 나타나면 |
| 6 | 6.3 실험 → B′ | Stage C 종료 뒤 |

### 6.2 지금의 운용 가설 (입증된 값이 아님 — 실사용 smoke로 보정)

- **노드 attach 바이트**: 상수로 정하지 않는다. r1의 8 KB와 r2의 ≈5 KB를 모두 철회한다. hook 여유는 run마다 달라지므로 6.1a `W-HOOK`이 attach 시점에 계산해 알린다. 참고로 스킬 없는 work render가 이미 약 4.7 KB라(`tests/golden/render/work-attempt-1.md`), 1단계 Claude host 세션의 여유는 수 KB 수준이다.
- **SKILL.md**: 규칙만 짧게 쓴다. 긴 설명과 예시는 별도 문서로 둔다. P4 설계 전까지는 사람이 필요할 때 여는 참조로 쓴다.
- **의존성**: 깊이보다 **폭**(전이 폐쇄 전체의 바이트)이 문제다. `af skill check` budget으로 확인한다.
- **층 구분**:
  - attach: 매 턴 지켜야 하는 규칙
  - review angle: reviewer당 1개, P1 뒤에는 inject 포함
  - host 사본: 사용자가 호출하는 유틸
  - v1 Android 묶음(88 KB)은 규칙 스킬 하나로 다시 쓰고, 원문은 attach하지 않는다.
- **실사용 기록**: run마다 `render.submitted.scope`, V27·W-V27 배너, rework 원인을 남긴다. 이것은 `measured`로 세지 않는다.

### 6.3 측정 (Stage C v2 종료 뒤, 사전등록)

- **질문을 좁힌다**: "hook 상한 안에 들어가는 크기의 스킬에서, 본문 인라인 vs 포인터"만 본다. 긴 스킬이나 20개 선택 문제로 일반화하지 않는다.
- **교란 통제**: 두 arm의 render 크기를 맞춰 **어느 arm도 suffix로 내려가지 않게** 한다. 캐시 온도와 실행 순서는 무작위화하고, 포인터 경로는 고정 길이로 둔다.
- **비교군**: native는 활성화 방식이 달라 순수 전달 축의 비교군에서 뺀다. 결과는 보고만 한다.
- **통계**: 과제 단위 군집으로 분석하고, 검정력을 사전에 계산해 표본 수를 정한다. `inconclusive`도 정식 결과다.
- **측정 항목**: 규칙 준수(독립 oracle), `render.submitted.scope`, 읽기 관측(P3d가 설계된 경우), 토큰·비용.

### 6.4 조건부

- **B′(plan에는 고정 attach → work에서만 경로 선택)**: 순방향이라 순환이 없다. **명시적 실험 후보로만 보존**한다. 6.3에서 인라인 이득이 확인되면 그때 설계한다. 단점: plan 예산 문제는 그대로이고, 경로 밖의 공통 규칙이 빠질 수 있고, 선택기 복잡도가 생긴다.
- **E. 노드 분할**: 3단계 `core-v2`에서 노드당 attach를 작게 나눈다.
- **QA 스킬의 gate화(#101 §10)**: 지금은 `manual` verifier로 한다. gate화의 전제 셋(checkout 밖 산출물 규칙, 브라우저 toolchain 등급, 증거 저장소)은 웹 run이 일상화된 뒤에 다룬다.

### 6.5 채택하지 않는 것
- **B(attempt 시작 시 경로 선택)를 지금 기본값으로 넣는 것**: 측정 전이고, 첫 work render의 입력이 `write_scope`뿐이다.
- **host catalog 혼합안(#100 §5)**: §11 개정이 선행돼야 하고, 근거 데이터가 없다.
- **pstack식 라우팅 표**: 결국 모델 판단이고, 증거는 자기 인용뿐이다.
- **hook 시점 경로 트리거(안 A)**: 입력이 host 도구 이벤트라 host 종류에 따라 판정이 갈린다.

## 7. 이 결론을 뒤집을 관측
- (§8.5 반영) W-HOOK의 예상과 실제 `render.submitted.scope`가 자주 어긋난다 → 먼저 같은 render 세대의 예상 바이트·실제 바이트·가변 suffix를 대조해 오차를 만든 입력을 찾고, 그다음 추정식을 보정한다. W-HOOK은 계속 경고 전용이다.
- (§8.5 반영) smoke에서 "규칙을 못 봤다"는 설명이 반복된다 → 자기 신고를 원인 확정으로 쓰지 않는다. 실제 scope, payload가 원문인지 포인터인지, 해당 revision·attempt의 전달 경로와 확인 가능한 읽기 증거를 대조한다. 미관측이면 전달 여부는 `unknown`으로 남긴다. 본문 도달이 확인돼도 이해·준수는 별도 oracle로 판정한다.
- (§8.5 반영) 실제 제출이 자주 `suffix`로 내려가고 실패·비용 증가가 함께 관측된다 → 노드 분할 E를 **비교 실험 후보**로 앞당긴다. 상관만으로 전달 실패를 확정하거나 기본값을 바로 바꾸지 않는다.
- 6.3에서 인라인이 포인터보다 유의하게 좋다 → B′ 설계를 앞당긴다.
- 후보 테스트를 실제로 돌려 보니 §3 판정이 바뀐다. 실행 권한이 허용되면 goose → ECC → pi-better-skills 순으로 확인한다.

## 부록: 고정 sha
- 검증: omp `594670d`, pi-mono `f409847`, pstack `ae5650f`, moru-core `335f005`, opencode `6d1c444`, gemini-cli `0ac57c0`, hermes-agent `c314285`, deepagents `41a282c`, superpowers `2ce8aa1`, codex `6163584`, openhands sdk `77e7ce7`, agent-flow v1 `b421c97`
- 후보: goose `cfb67d7`, ECC `b38be6a`, xum `1cf59ad`, pi-better-skills `447a0ca`, continue v2.1.0 `b238c1f` / HEAD `5522c6f`, qwen-code `e77f73e`, cline v3 `e1bdeef`, vscode `56cd2a5`, vscode-copilot-chat `5863f5a`, zed `8a47b35`, crush `3b1f860`, Roo-Code `b867ec9`, trust-no-agent `5709a2a`, claude-flow `5f3dacc`
- 비교: eslint `896b8ad`, eslint/rewrite `9aa97f2`, semgrep `692bfae`, hmarr/codeowners `11d3ff2`, gitlab `e6815ada`, bazel `25638bf`, aider `5dc9490`, cody-public-snapshot `8e20ac6`
- v2: `76653a0` + `feat/1b-node-npm-ci`

관련: #98(열어 둠), #100·#101(이 이슈로 통합하고 닫음), #12, #32.

## 8. 영상 3개 대조: #102에서 취할 것과 보류할 것

**판정: §6의 r3 방향은 유지한다. 영상들은 필수 스킬을 줄이거나 새 gate를 넣을 근거가 아니다. 지금 우선할 것은 reviewer 전달 결함(P1·P2), 관측 수준의 정직한 표시, 실제 실패 사례를 이용한 평가다. 다만 §7의 W-HOOK 기반 원인 단정은 정정해야 한다.**

이 절은 외부 사례를 현재 설계와 대조한 **설계 검토**다. 새 구현·실험 성공·기본값 승격을 뜻하지 않는다. 저장소의 기준은 #102 r3와 [`AGENTS.md@76653a0`](https://github.com/chonamdoo/agentFlow/blob/76653a0/AGENTS.md)다. 본문에 이미 기록된 코드 확인을 재사용한 부분과 이번 외부 자료 확인을 구분한다.

### 8.1 출처와 확인 범위

| 자료 | 실제 확인한 범위 | 인용할 때의 한계 |
|---|---|---|
| [① Claude Code, 완료했다고 끝이 아니다: 검증과 리뷰 루프 만들기](https://www.youtube.com/watch?v=IGTdL4IPLq8), Tech Bridge | 전체 영어 자동 자막과 설명, 공식 원문 대조 | 영상 프레임 전체를 시청한 것은 아니다. 자동 자막의 파일명·제품명 오기는 공식 문서로 보정했다. 영상 측 구현 예시와 Anthropic의 실제 운용을 구별한다. |
| [② AI 코드 리뷰 에이전트, 직접 만들 때 놓치기 쉬운 것들](https://www.youtube.com/watch?v=6slamFlG96Q), Tech Bridge | 제공된 영어 자동 자막 전체와 공식 동반 글·연구 대조 | 인트로 자막은 불완전하다. 강연의 경험적 주장, 업체 자체 실험, agentFlow 설계 추론을 구별한다. |
| [③ AI Engineer: Manish Kapur·Addy Osmani 대담](https://www.youtube.com/watch?v=AnsXWH2_EBU) | 사람이 교정한 영어 자막 전문(50 turn, 발화별 타임스탬프·화자 표시) — [`BubbleBrainBB/bubbles-brain@6dbcc3f`](https://github.com/BubbleBrainBB/bubbles-brain/blob/6dbcc3f/astro/src/data/transcripts/ai-engineer-anthropic-30000-changes.json)(출처 표기: YouTube 자동 자막을 음성과 대조해 교정). 관련 Anthropic 공식 글 별도 확인 | 제3자 교정본이다. 영상 프레임(슬라이드)은 보지 않았다. 발표자 소속 회사의 자체 수치(Sonar 설문)와 출처 미표기 수치(CircleCI)는 근거로 쓰지 않는다. |

세 자료 어느 것도 **20개 이상의 필수 스킬을 전부 읽고 따르는 문제**, 특정 토큰 수에서의 지시 이행 실패율, agentFlow의 인라인·포인터 효과를 직접 실험한 근거로 삼을 수 없다. 큰 컨텍스트 창, 정확한 전달, 작업 중 유지, 실제 준수는 서로 다른 문제다.

### 8.2 ① 검증·독립 리뷰·수렴: 받아들일 부분과 과장하면 안 되는 부분

**영상의 주장**

- [02:09–02:53](https://www.youtube.com/watch?v=IGTdL4IPLq8&t=129s): 완료 선언보다 실행 가능한 검사와 결과를 요구한다.
- [02:53–04:53](https://www.youtube.com/watch?v=IGTdL4IPLq8&t=173s): 요구사항·eval·목업을 먼저 만들고 검토한 뒤 구현하는 skill 예시.
- [04:55–07:26](https://www.youtube.com/watch?v=IGTdL4IPLq8&t=295s): 구현자와 다른 문맥의 reviewer, 명시적인 리뷰 규칙, builder/verifier/reviewer 분리.
- [08:08–08:55](https://www.youtube.com/watch?v=IGTdL4IPLq8&t=488s): 반복 실수와 오탐에서 규칙을 제안하고 승인 후 반영.
- [10:41–11:32](https://www.youtube.com/watch?v=IGTdL4IPLq8&t=641s): 수정분 중심 재검토, 기존 지적 반복 방지, 결함 유형 단위 수정, 반복 상한.
- [11:33–13:52](https://www.youtube.com/watch?v=IGTdL4IPLq8&t=693s): 새 사용자 관점 검사와 복구 가능성.

**원문 대조와 비판**

[Anthropic 원문](https://claude.dev/blog/solving-code-review-at-anthropic/)(2026-10-15)에서 원문 발췌로 확인되는 것은 "라운드 상한"과 "처음 몇 차례 뒤에는 새 diff만 재검토"다. **"3회"라는 숫자는 2차 출처**([InfoQ](https://www.infoq.com/news/2026/10/anthropic-code-review/)·developersdigest)이고, **"기존 지적 반복 금지"는 원문 정책이 아니라 [CMU 이슈 #89](https://github.com/quantit-cmu-mscf-2026-fall/cmu-mscf-2026/issues/89) 댓글의 제안**이다(이 세션의 네트워크 정책상 claude.dev 원문 직접 열람은 못 했다). 영상의 “첫 회 이후”와 자체 루프 “최대 5회”는 동일 규칙이 아니다. 3회나 5회를 agentFlow의 최적값으로 복제할 근거는 없다.

특히 **59%는 동일 지적을 59% 반복했다는 통계가 아니다.** 나중에 발견한 문제의 코드가 최초 리뷰 때부터 존재했다는 뜻이다. 따라서 중복 제거만으로 해결되는 문제가 아니라, 첫 리뷰의 탐지 범위와 후속 리뷰의 수렴을 함께 다뤄야 한다. 공식 글도 실제 버그 탐지를 먼저, 반복 감소를 다음 목표로 둔다.

**#102에 미치는 영향**

1. v2의 verify/review gate, 독립 reviewer, ledger를 영상의 새 아이디어처럼 다시 만들지 않는다. 기존 기구가 **이번 revision과 현재 pin에 대해** 어떤 증거를 만들었는지를 점검한다. 오래된 evidence를 새 코드에 재사용하지 않는 문제는 이미 INV-5의 계약이다.
2. reviewer에게 규칙 파일이 “있다”는 사실과 실제 reviewer 입력에 포함됐다는 사실을 구별한다. 이것은 P1·P2를 우선해야 할 직접적인 이유다.
3. P1 sentinel guard가 확인할 대상은 **worker P3와 reviewer용으로 구성한 스킬 바이트 집합·순서·digest의 동등성**이다. 이 테스트를 통과했다고 provider 도달·주의·이해·준수까지 증명한 것으로 표시하면 안 된다.
4. 향후 수렴 실험은 “수정 diff + 미해결 findings + 영향받는 의존 범위”를 함께 제공한다. diff 중심은 주변 코드 열람 금지가 아니다. 새로운 회귀를 찾을 문맥을 잘라 비용만 줄이면 성능 저하다.
5. 반복 상한에 닿았다는 이유로 성공 처리하지 않는다. 현재 상태·예산 계약을 먼저 대조하고, 새 상태가 필요하면 별도 설계한다. 모델 리뷰 문구만 바꿔 gate·상태 전이를 우회하지 않는다.
6. 반복 실수는 곧바로 필수 스킬에 누적하지 않는다. 재현 사례, 기존 규칙과 중복·충돌 여부, 오탐 감소 여부를 확인한 뒤 명시적으로 수정하고 새 treatment로 측정한다.

첫 사용자 black-box 검사는 유용한 별도 가설이지만, 별도 context window만으로 코드 지식이 격리되는 것은 아니다. 실제 데이터와 코드 접근을 분리할 실행 환경이 필요하므로 현재 §6.4의 manual verifier 및 QA gate화 보류를 유지한다. Git 복구도 외부 발송·결제·데이터 삭제까지 되돌리는 보장은 아니다.

### 8.3 ② 리뷰 에이전트의 평가·맥락·모델 배분: 필수 스킬 생략의 근거로 쓰지 않는다

**영상의 주장**

- [03:40–05:19](https://www.youtube.com/watch?v=6slamFlG96Q&t=220s): 실제 결함과 사소한 지적을 구별하도록 리뷰 기준을 구체화한다.
- [05:19–06:35](https://www.youtube.com/watch?v=6slamFlG96Q&t=319s): 사고를 유발한 과거 PR로 평가셋을 만든다.
- [06:35–08:26](https://www.youtube.com/watch?v=6slamFlG96Q&t=395s): 작성 모델과 다른 모델로 리뷰하는 model inversion.
- [09:18–11:36](https://www.youtube.com/watch?v=6slamFlG96Q&t=558s): 관련 코드·문서·요구사항·사고 이력 검색.
- [11:48–13:21](https://www.youtube.com/watch?v=6slamFlG96Q&t=708s): 실행 환경을 갖춘 검증.
- [13:21–15:14](https://www.youtube.com/watch?v=6slamFlG96Q&t=801s), 특히 [14:50](https://www.youtube.com/watch?v=6slamFlG96Q&t=890s): 탐색·맥락 선별과 중요한 판단에 모델 비용을 다르게 배분한다.

[Greptile 공식 동반 글](https://www.greptile.com/blog/how-to-build-a-code-review-agent)은 같은 강연의 정리다. 별도의 독립 재현 연구로 세지 않는다. 발표의 운영비·하위작업 수·frontier 사용 비중은 agentFlow의 예산 추정치로 가져오지 않는다. “QA가 거의 해결됐다”, “불필요한 파일은 절대 읽지 않는다”는 표현 역시 완전성 보장이 아니다.

**교차모델 수치 정정**

[Greptile의 공식 model-inversion 연구](https://www.greptile.com/blog/model-inversion)는 Claude 작성 500 PR, Codex 작성 500 PR, 약 1,500개의 정답 버그 코멘트, PR당 3회 리뷰, LLM judge 매칭을 사용했다. 공개 표에서 고심각도 recall은 다음과 같다(이 세션에서 greptile.com 직접 열람 불가 — 수치는 원문을 인용한 [`xiechimon/cairn#1774`](https://github.com/xiechimon/cairn/issues/1774)와 검색 요약으로 대조, 원문 차트 미확인).

| 작성 코드 | 같은 계열 reviewer | 다른 계열 reviewer | 차이 |
|---|---:|---:|---:|
| Claude 작성 | Opus 4.7: 60.0% | GPT 5.5: 62.0% | +2.0%p |
| Codex 작성 | GPT 5.5: 50.5% | Opus 4.7: 53.7% | +3.2%p |

영상·동반 글의 “약 10%”를 이 표에서 보편적으로 재현할 수는 없다. 표본·집계·시점 차이 가능성이 남는다. 더구나 고심각도 버그 recall 차이를 운영 장애 확률의 동일한 감소로 바꾸는 것은 잘못이다. 업체 자체 평가이고, 정답 구성·작성자 분류·LLM judge·모델 및 harness 차이의 한계가 있다. precision과 비용까지 같은 정도로 개선됐다고 결론내릴 수도 없다.

**#102에 미치는 영향**

- **필수 절차와 선택 자료를 나눈다.** 현재 명시적으로 attach한 스킬 및 의존성 계약을 기준으로 완전성을 다룬다. semantic top-k가 필수 항목을 잘라내거나 host가 추측한 업무 유형으로 암묵 활성하는 안은 채택하지 않는다.
- 비용 최적화 대상은 우선 중복 출력, 관련 없는 코드·예시, 이미 유효하게 확보한 선택 자료다. “주변 자료를 잘 고른다”와 “필수 스킬을 덜 읽는다”를 같은 최적화로 취급하지 않는다.
- 규칙 요약은 손실 가능성이 있다. §6.2의 Android 묶음 재작성도 단순한 길이 감소로 성공 판정할 수 없다. 기존 필수 의무와 새 규칙의 대응, 누락·충돌, 과제별 준수를 확인해야 하며, 실제로 필수 원문 로딩이 요구되는 범위는 요약으로 대체할 수 없다.
- P4는 단순 링크 추가가 아니다. 원문과 참조의 pin·digest·복사·접근 범위·treatment 결속이 필요하다는 기존 보류를 유지한다.
- 다른 모델 reviewer는 보완책이다. 동일한 누락 맥락·틀린 oracle·불충분한 테스트를 공유하면 오류도 함께 남는다. reviewer 모델 교체·혼합을 기본값으로 넣기 전에 현재 P1·P2의 전달 결함과 평가 기준을 먼저 정리한다.

### 8.4 ③ 검증 병목과 인간 판단: 공식 글로 확인한 제한적 결론

**자막 전문으로 확인한 발언**(제3자 교정본, 화자 표시 기준):

- [05:38](https://www.youtube.com/watch?v=AnsXWH2_EBU&t=338s)–[08:21](https://www.youtube.com/watch?v=AnsXWH2_EBU&t=501s) Osmani: Anthropic 리뷰 절차는 Claude 1차 리뷰 → "실제 사용자처럼" E2E·브라우저 확인·lint → 편집마다 hook이 diff를 보고 고치는 루프 → 팀 취향을 공유 `CLAUDE.md`·`AGENTS.md`에 성문화해 리뷰 때 참조 → **사람은 에이전트가 낸 증거(브라우저 클릭 영상·스크린샷)를 확인**.
- [08:29](https://www.youtube.com/watch?v=AnsXWH2_EBU&t=509s) 이후 Osmani: 유용한 테스트로 E2E·property test·시각 검증을 꼽는다. "검증 장치가 있으면 품질 2–3배"는 수치 근거 없는 경험담이다.
- [11:38](https://www.youtube.com/watch?v=AnsXWH2_EBU&t=698s)–[13:19](https://www.youtube.com/watch?v=AnsXWH2_EBU&t=799s) Kapur: 결정적 계층(버그·보안 패턴) → 에이전트 리뷰 계층(논리·의도) → 공급망 계층, 모든 루프(에이전트 루프·CI·유지보수)에서 zero-trust 검증. 자사 제품(Sonar) 맥락의 주장이다.
- [13:37](https://www.youtube.com/watch?v=AnsXWH2_EBU&t=817s) Osmani: 기업의 3대 관심사는 통제·권한·샌드박스.
- [17:18](https://www.youtube.com/watch?v=AnsXWH2_EBU&t=1038s) "언제 merge해도 안전한가" → "문제가 없다고 완전히 확신하거나 최대한 완화했을 때"(정성적 기준). "2027년 말 dark factory?" → "dark corner가 있는 light factory" — 사람 없는 자동 merge를 주장하지 않는다.

**agentFlow 대조(자막 기준)**:
- "편집마다 hook이 diff를 검사"는 v2가 **의도적으로 하지 않는** 것이다. 편집 시점 검사는 live 트리를 보므로 #98 B4(작업 중 편집이 테스트를 깨뜨림)의 원인이 된다. v2는 커밋된 sha만 clean checkout에서 검사한다.
- "사람이 에이전트의 증거(영상·스크린샷)를 확인"은 v2에서는 **증거를 제어기가 만들고 sha에 결속**해야 한다. 브라우저·시각 검증과 증거 저장소의 공백은 §6.4 보류 항목과 같은 자리다.
- "팀 취향을 `CLAUDE.md`·`AGENTS.md`에": **agentFlow는 이 파일들에 쓰지 않는다**(install은 host adapter가 정한 기계 로컬·untracked 위치에만 쓴다 — AGENTS.md; `install --migrate-root-context`는 보고 전용·쓰기 0). 팀 파일은 팀 소유로 그대로 둔다. 그런데 **v2 reviewer는 그 파일을 읽지 않는다**: Claude reviewer는 `--safe-mode`(CLAUDE.md·hook·skill 비로딩), Codex reviewer는 `project_doc_max_bytes=0`(`crates/af-review/src/launch.rs:7,31,49`, 설계 §8.2 reviewer 격리, 원장 #344). worker(host 세션)는 host가 그 파일을 읽는다. 따라서 **팀 취향이 `CLAUDE.md`에만 있으면 worker에는 닿고 reviewer에는 닿지 않는다.** reviewer가 판정해야 할 팀 규칙은 review angle에 붙인 스킬(P1 뒤 inject 포함)로 전달해야 한다 — 이것도 P1을 먼저 하는 이유다. reviewer 격리를 풀어 팀 파일을 읽게 하는 안은 채택하지 않는다(격리 목적: worker가 고칠 수 있는 파일이 reviewer 판정을 조종하지 못하게).

[Anthropic 공식 Scion 글](https://www.anthropic.com/research/redesigning-source-control)은 2026년 5월 약 2,500에서 9월 하루 30,000건 이상으로 늘어난 **병합된 코드 변경**을 자체 보고한다. PR 수·배포 수·무인 승인 수로 바꾸지 않는다. Scion 팀은 모든 change request를 사람이 리뷰하되 변경 의도를 중시한다고 설명하며, 인간이 시스템 제약 위반과 과도한 방어적 구현을 막아야 했다고 적었다. 적대적 리뷰도 근시안적일 수 있고, 거대 저장소·토큰 지출 여력은 특수 조건이라고 명시한다.

**agentFlow에 대한 추론:** 검증 계층 수나 agent 수를 늘리는 것보다, 각 계층이 무엇을 증명하며 무엇을 놓치는지 명시하는 일이 먼저다. 외부 팀의 규모를 근거로 agentFlow의 결정론적 계약을 깨거나 과도한 수집기·gate·분류기를 추가하지 않는다. 위 수치를 생산성 12배의 인과 증거나 “사람 없이 3만 PR 자동 병합”의 근거로 쓰지 않는다.

세 번째 영상의 설문 수치(Sonar 자사 설문의 76%·31%·5% 등)와 출처 링크가 없는 CircleCI 수치는 이 절의 근거에서 제외한다.

### 8.5 현재 r3에서 바로 고칠 문장: W-HOOK은 원인 판정기가 아니다

§6.1a는 W-HOOK을 `prefix + suffix 하한` 기반의 **사전 추정·경고**로 정의한다. 그런데 §7은 이를 `full/suffix`의 확정값처럼 사용하고 실패 원인까지 단정한다. 두 절이 맞지 않는다.

다음 네 단계를 분리해야 한다.

1. **예상 전송 크기:** attach·check 시점 W-HOOK. 가변 suffix가 커질 수 있어 “경고 없음”은 full 보장이 아니다.
2. **실제 제출 범위:** `render.submitted.scope`. 이는 hook·launcher 자기 출력의 관측이다.
3. **본문의 실제 도달·유지:** provider 요청 또는 성공한 읽기 결과로 어느 범위까지 확인했는지. 현재 미관측 부분은 `unknown`이다.
4. **규칙 준수:** 과제 결과를 별도 oracle로 판정한 것. 읽기 성공이나 모델의 “읽었다/못 봤다”는 말로 대체하지 않는다.

실제 `scope=full`이어도 S2 pointer arm처럼 SKILL.md 자체가 포인터일 수 있다. `scope=suffix`여도 해당 파일을 성공적으로 읽었을 수 있다. 따라서 어느 쪽도 전달 실패 또는 준수 실패의 충분조건이 아니다.

**§7의 관련 세 항목은 다음으로 교체할 것을 제안한다.**

- W-HOOK의 예상과 실제 `render.submitted.scope`가 자주 어긋난다 → 먼저 같은 render 세대의 예상 바이트·실제 바이트·가변 suffix를 대조한다. 어떤 입력이 오차를 만들었는지 확인한 뒤 추정식을 보정한다. W-HOOK은 계속 경고 전용이다.
- smoke에서 “규칙을 못 봤다”는 설명이 반복된다 → 자기 신고를 원인 확정으로 쓰지 않는다. 실제 scope, payload가 원문인지 포인터인지, 해당 revision·attempt의 전달 경로와 확인 가능한 읽기 증거를 대조한다. 미관측이면 전달 여부는 unknown으로 남긴다. 본문 도달이 확인돼도 이해·준수는 별도 oracle로 검증한다.
- 실제 제출이 자주 suffix로 내려가고 실패·비용 증가가 함께 관측된다 → 노드 분할 E를 **비교 실험 후보**로 앞당긴다. 상관만으로 전달 실패를 확정하거나 즉시 기본값을 바꾸지 않는다. 분할은 handoff·반복 로딩·전역 규칙 누락이라는 새 비용을 만들므로 같은 과제로 비교한다.

이 정정은 새로운 runtime 차단이나 gate 입력을 만들지 않는다. P3d를 구현하기 전에도 현재 증거의 한계를 정확히 기록할 수 있다.

### 8.6 채택·보류와 정확한 영향 범위

| 판단 | 할 일 | 현재 대비 영향 | 장점 | 비용·한계 |
|---|---|---|---|---|
| 지금 문서 정정 | 8.1 확인 범위, 8.5 W-HOOK 인과 단정 정정, 외부 수치 주의 반영 | 이슈·보고 해석. 코드 변경 없음 | 잘못된 진단으로 설계를 바꾸는 위험 감소 | 전달 결함 자체는 남음 |
| 기존 순서 유지 | P3a·b/P5 → 경고 전용 W-HOOK → P1/P2 → smoke | #102 r3의 범위. P1은 reviewer 입력을 바꾸는 새 treatment | 확인된 결함과 기록 불일치 해소 | Stage C에 수정본 투입 금지; 재측정 필요 |
| P1/P2 검증 보강 | 원문·inject·digest·역할·재개/재시도의 부정 사례를 guard에 포함 | 기존 bundle 무결성과 render 계약 검사. provider 도달 보증으로 확대하지 않음 | 잘못된 성공·보장 표기 탐지 | guard 통과가 실제 준수의 증거는 아님 |
| 지금 평가 설계 | #98 및 P1/P2 실패를 재현하는 과제·정답 기준 정리 | offline harness와 사전등록. 완료 판정 변경 없음 | 실제 결함을 놓치는 평가 방지 | 작은 고정 셋 과적합, 독립 판정 비용 |
| 설계 후 실험 | 리뷰 수렴 기록·재검토 범위·교차모델 비교 | 현행 evidence/round/budget 계약 확인 후 새 treatment로 분리 | 반복 비용과 누락 원인 계량 | 줄어든 코멘트·round 수만으로 품질 개선 판정 불가 |
| 계속 보류 | P3d 수집기, P4 files_available, B′ 기본값, QA gate화 | adapter·스키마·pin·참조 접근·권한·treatment 설계 필요 | 성급한 코어 복잡도 증가 방지 | 실제 도달의 관측 공백은 계속 명시해야 함 |
| 채택하지 않음 | host 읽기 여부를 gate/next 입력으로 사용, 새 스킬 읽기 선차단, run 중 위험 분류로 gate 집합 변경 | 현재 AGENTS.md 및 #102 계약과 충돌 | 기존 결정론·host 독립성 유지 | 원한다면 별도 설계 변경 검토부터 필요 |

**보존할 경계**

- `render.emitted`, `render.submitted`, 읽기 관측, retention은 완료 증거로 승격하지 않는다.
- `next(ledger, policy)`에 host별 관측을 새 판단 근거로 넣지 않는다. host마다 같은 작업의 허용·완료가 달라져서는 안 된다.
- 스킬·gate는 명시 pin 계약을 유지한다. 발표의 위험 classifier를 run 중 profile·gate 변경기로 가져오지 않는다.
- 손상 bundle의 기존 무결성 검사와 “스킬을 읽었는지 보고 작업을 막는 새 사전 차단”을 구별한다. P1의 `bundle_invalid`를 후자로 확대하지 않는다.
- Stage C v2 동결 `4cb0eb9`에는 새 prompt·reviewer 입력·모델 배분을 섞지 않는다. main 개발과 실험 treatment는 분리한다.
- 현재 INV-5·독립 reviewer·verify 결과 구분을 새로운 결함처럼 다시 등록하지 않는다. 이번 제안은 기존 계약의 정확한 검증과 공백의 측정이다.

### 8.7 무엇을 측정해야 제안이 달라지는가

먼저 §6.3의 **작은 스킬, 인라인 대 포인터** 질문을 유지한다. 여기에 스킬 개수·모델 혼합·위험 분류·수렴 정책을 한꺼번에 섞지 않는다. 이후 확장은 별도로 사전등록한다.

**평가 축**

| 축 | 측정할 것 | 주의 |
|---|---|---|
| attach 완전성 | 명시된 필수 스킬·전이 의존성 중 올바른 버전/digest가 render 산출에 포함된 비율 | 선택 집합 자체가 틀리면 높은 비율도 의미 없다. 정답 집합을 과제별로 먼저 정한다. |
| 전송·읽기 | 실제 scope, 바이트, 본문/포인터 구분, 성공한 읽기 결과의 범위·절단·귀속 | P3d 설계 전에는 확인 가능한 범위만 기록. unknown을 실패·성공·0으로 바꾸지 않는다. |
| 준수·과제 성공 | 필수 규칙별 독립 oracle, 최종 동작, 회귀, 정확한 revision의 검증 | 모델 자기 신고나 읽기 로그를 준수 정답으로 쓰지 않는다. |
| 리뷰 품질 | 실제 결함 recall, 오탐/유해 수정 비율, 결함 유형별 결과 | 코멘트가 적어지거나 “통과”가 늘었다는 이유만으로 개선이 아니다. |
| 수렴 | 최초 리뷰에서 잡은 결함, 뒤늦은 기존 결함, 중복 지적, 새 회귀, 해결까지 round | “59% 기존 코드”와 “동일 지적 반복”을 별도 분류한다. |
| 비용 | 입력·출력·캐시 토큰, 비용, 지연, 사람의 검토·수정 시간 | token 절감 대신 누락·재작업이 늘면 개선으로 보지 않는다. |

최소 회귀 과제에는 worker만 전달 성공/reviewer 누락, 같은 이름·다른 digest, 깨진 inject, 포인터 경로 실패, tool 출력 절단, 압축·재개 후 누락, 필수 의존성의 폭, 충돌 지침, 오래된 evidence를 새 revision에 붙이려는 경우를 포함한다. 이미 존재하는 guard는 재사용하고 누락된 경우만 추가한다.

교차모델 실험은 같은 과제·자료·권한·예산에서 모델 축만 바꾸고, 각 조건을 반복 실행한다. 작성 모델을 식별할 수 없는 혼합 작성 사례는 임의로 한 모델에 귀속시키지 않는다. 과제 단위 군집, 실행 순서·캐시 통제, 신뢰구간과 검정력을 유지한다.

20개 이상 스킬과 단계별 로딩은 별도 후속 질문이다. 모든 필수 의무를 보존하는 기준선을 두고, 한 번에 로딩하는 방식과 단계별 전달 방식의 누락·준수·비용을 비교한다. 앞선 작은 스킬 실험의 결과를 이 문제의 답으로 확대하지 않는다.

**변경 판단 기준:** 사전등록된 최소 효과와 품질 비열등 조건을 충족할 때만 비용 최적화·모델 배분·선택 방식의 기본값 승격을 검토한다. 기준과 표본 수를 결과를 본 뒤 정하지 않는다. `inconclusive`는 그대로 남긴다. smoke의 체감 개선은 measured 승격 근거가 아니다.

### 8.8 정리

세 자료에서 agentFlow가 가져올 핵심은 **완료 주장보다 실행 증거, 필수 절차와 선택 맥락의 구별, 독립적으로 검증한 리뷰, 비용까지 측정하는 수렴**이다.

#102의 당장 필요한 변화는 새 리뷰 시스템이나 더 많은 gate가 아니다. P1·P2를 현재 계약대로 고치고, W-HOOK·scope·본문 도달·준수를 섞어 말하지 않으며, 실제 실패 과제로 효과를 측정하는 것이다. 세 번째 영상은 교정 자막 전문으로 §8.4를 보완했다(영상 프레임·슬라이드는 미확인).

---
_Generated by [Claude Code](https://claude.ai/code)_
