최종 판정은 **§6 일괄 채택 보류, 수정 후 재검토**다. B의 당장 도입 철회는 타당하지만, P1–P5의 영향 범위와 “Stage C 동결과 무충돌”은 과소평가됐다. 특히 §4의 전달량 해석과 §6.2의 8KB 보장은 성립하지 않는다. **[코드 확인·데이터 확인]**

v2는 현재 `cfe5394`를 읽었고, 핵심 reviewer·suffix 코드는 이슈 기준 `76653a0`에서도 대조했다.

인용 표본 판정은 다음과 같다. 외부 저장소 8개의 HEAD는 부록 SHA와 일치했다.

| 주장 | 판정·확인 수준 | file:line |
|---|---|---|
| OMP 요약 입력의 tool result는 2,000자 제한 | CONFIRMED · 코드 확인 | [utils.ts:135](<src>/omp/packages/agent/src/compaction/utils.ts:135) |
| pi 설명 초과는 경고이며 로딩 지속 | CONFIRMED · 코드 확인 | [skills.ts:315](<src>/pi/packages/coding-agent/src/core/skills.ts:315) |
| Codex core host의 본문 절단은 agent-plugin에 한정 | CONFIRMED · 코드 확인 | [host_prompt.rs:79](<src>/codex/codex-rs/ext/skills/src/host_prompt.rs:79) |
| Continue HEAD에도 선택 함수 호출자 존재 | CONFIRMED · 코드 확인 | [getSystemMessageWithRules.ts:348](<src>/continue/core/llm/rules/getSystemMessageWithRules.ts:348) |
| goose mock provider 요청에 system 내용 단언 | CONFIRMED · 코드 확인 | [prompt_skill_lifecycle.rs:27](<src>/goose/crates/goose/src/agents/state_machine/tests/prompt_skill_lifecycle.rs:27) |
| pi-better-skills 압축 후 재주입 테스트 존재 | CONFIRMED · 코드 확인, 실행 아님 | [glob-injection.test.ts:388](<src>/pi-better-skills/tests/glob-injection.test.ts:388) |
| xum “11번째 이후 버림” | PARTIAL · 코드 확인. **최신 10개를 보존**하고 오래된 항목을 버린다 | [loadedSkillSnapshots.ts:289](<src>/xum/src/node/services/agentSkills/loadedSkillSnapshots.ts:289) |
| ECC 32,000바이트 초과 거부 | CONFIRMED · 코드 확인 | [context-selection.js:273](<src>/everything-claude-code/scripts/lib/context-selection.js:273) |
| v2 reviewer가 inject를 읽지 않음 | CONFIRMED · 코드 확인 | [review.rs:845](crates/af-cli/src/review.rs:845) |
| S2 on은 스킬 이름조차 인라인으로 못 받음 | **WRONG · 코드 확인. suffix에 이름이 있다** | [render.rs:1345](crates/af-core/src/render.rs:1345) |
| S3 “압축 뒤 4–9회 재제출” | PARTIAL · 코드·데이터 확인. 4–9는 **run 전체 제출 횟수**다 | [runner.py:469](evals/skills/harness/runner.py:469), [results.jsonl:73](evals/skills/results/stage-p-2026-10-29/results.jsonl:73) |

§4의 **수치는 맞고, 인과 해석은 과도하다**. 130행 중 S2 40행을 직접 재집계했다. **[데이터 확인]**

| S2 arm | run 수 | 기록된 scope | 준수 |
|---|---:|---|---:|
| on | 10 | 전부 suffix | 40/40 |
| pointer | 10 | 전부 full | 39/40 |
| native | 10 | 해당 기록 없음 | 39/40 |
| off | 10 | 해당 기록 없음 | 27/40 |

근거: [results.jsonl:31](evals/skills/results/stage-p-2026-10-29/results.jsonl:31)부터 70행.

`scope`는 **hook이 제출한 render 부분**이다. suffix에서는 안정 prefix가 파일로 빠지지만 스킬 이름 메타데이터는 남는다. 따라서 “on의 규칙·설명 인라인 노출이 작았다”는 타당하고, **“모델이 총량으로 덜 받았다”는 미확인**이다. 파일 읽기를 모르기 때문이다. pointer의 `full`도 본문 인라인을 뜻하지 않는다. 하네스가 SKILL.md를 포인터 문장으로 바꿨다. ([hook.rs:1170](crates/af-cli/src/hook.rs:1170), [runner.py:69](evals/skills/harness/runner.py:69)) **[코드 확인]**

그러므로 “인라인≈포인터”나 동등성의 근거로 쓸 수 없다. 긴 본문 인라인은 미측정이며, 40개 규칙 판정도 독립 표본 40개가 아니라 과제 10개에 묶여 있다. **[데이터 확인·미확인]**

B 철회는 **당장 기본값으로 도입하지 않는다는 의미에서 지지**한다. 다만 Fable의 순환 논증은 일반적 불가능성 증명이 아니다. `고정 plan attach → plan → write_scope → work 선택`은 순방향이다. plan 자체에도 같은 선택을 적용할 때 의존 고리가 생긴다. `errors.py` 사례는 plan 노출 필요성을 보여줄 뿐이다. ([설계:697](docs/design/agent-flow-v2-design.md:697)) **[코드 확인]**

또 “changed_paths는 verify 뒤에만 생긴다”는 틀렸다. `continue`의 tree 관측도 기록한다. 다만 최초 작업의 미래 변경 경로를 제공하지는 못한다. ([lifecycle.rs:846](crates/af-cli/src/lifecycle.rs:846)) 측정 원칙은 기본값 승격을 제한하며, 모든 실험 기구를 금지하지 않는다. ([AGENTS.md:38](AGENTS.md:38)) **[코드 확인]**

| 항목 | 실제 결함·필요? | 영향 범위 정확성 | AGENTS.md·동결 판정 |
|---|---|---|---|
| P1 | 실결함 | 과소. inject 검증·메타데이터·예산 계수와 render 형식까지 영향 | Decision 알고리즘 불변과 reviewer 판정 불변은 다르다. 모델 입력 변경은 새 T 필요. [설계:508](docs/design/agent-flow-v2-design.md:508) **[코드 확인]** |
| P2 | 실결함 | “값 하나”로 부족. Codex의 `system_append`도 부정확하며 Claude도 suffix는 파일 경로로 요청 | 관측 정정은 허용. 전체 render와 prefix의 보장 범위를 구분해야 한다. [launch.rs:118](crates/af-review/src/launch.rs:118) **[코드 확인]** |
| P3 | a/b 필요, c는 가독성 개선, d는 미설계 | status는 이미 scope를 표시한다. d는 adapter·수집기·fact 설계가 필요 | `full=본문 전달` 표시는 오판. c의 모델 노출 문구도 T 대상일 수 있다. [lifecycle.rs:1855](crates/af-cli/src/lifecycle.rs:1855) **[코드 확인·미확인]** |
| P4 | 선언 공백은 실재 | parser 외 참조 파일 pin·복사·digest·접근성·render 배선 필요 | 암묵 활성 없이 설계 가능하지만 “연결만”은 아니다. [skillset.rs:291](crates/af-cli/src/skillset.rs:291), [interp.rs:1143](crates/af-cli/src/interp.rs:1143) **[코드 확인]** |
| P5 | 관계 설명은 필요 | 8,000 est_tokens는 약 32,000바이트 render 예산, 10,000바이트는 전송 상한이다 | 단위 환산과 상한 통합은 다르다. 하나로 합치면 동작 변경이다. [render.rs:167](crates/af-core/src/render.rs:167) **[코드 확인]** |

P3(d)는 자동으로 금지되는 안은 아니다. 그러나 현재 spool도 **untrusted routing data**다. “읽었다”는 모델 문장이나 읽기 요청만으로 본문 도달을 인정하면 자기 신고를 관측으로 세탁한다. 성공한 도구 결과의 digest·범위·절단 여부와 미관측 상태를 구별해야 하며, 주의·이해·준수의 증거로 승격해서는 안 된다. ([interp.rs:676](crates/af-cli/src/interp.rs:676), [AGENTS.md:27](AGENTS.md:27)) **[코드 확인]**

런타임 절대 경로 자체는 금지가 아니다. 기존 render-pointer도 사용한다. 위험은 기계별 경로를 공유 선언이나 완료 판정에 결합하는 것이다. 읽기 미관측을 새 사전 차단 규칙으로 만드는 것도 금지다. ([AGENTS.md:23](AGENTS.md:23), [AGENTS.md:33](AGENTS.md:33)) **[코드 확인]**

§6.2의 8KB·4KB·깊이 1·inject 기본 금지는 **입증된 최적값이 아닌 운용 가설**이다. 스킬 없는 work golden부터 4,711바이트다. 여기에 8KB면 hook 상한을 넘으므로 “본문 고정”을 보장하지 못한다. ([work-attempt-1.md:1](tests/golden/render/work-attempt-1.md:1)) 20×4KB를 attach하면 대개 hook 이전 V27에서 거부된다. 소수 attach를 지켜도 의존성의 **폭**, SPEC·참조 목록·rework가 예산을 소모한다. 깊이 1은 폭을 제한하지 않는다. ([start.rs:3113](crates/af-cli/src/start.rs:3113)) **[코드 확인·효과 미확인]**

§6.3의 한 축 실험은 **상한 안의 작은 스킬에 대한 제한된 A/B**로는 가능하다. native는 활성화 방식까지 달라 순수 전달 축의 비교군이 아니다. 치명적 교란은 arm별 캐시 온도·실행 순서·가변 포인터 경로, render 크기와 host 상한 초과다. 특히 한 arm만 suffix로 내려가면 스킬뿐 아니라 제어 규칙 노출도 달라진다. 작은 본문 결과를 긴 스킬·20개 선택 문제에 일반화할 수 없다. **[코드 확인·실험 효과 미확인]**

반대 제안은 다음 범위로 제한한다.

| 선택 | 영향 범위 | 현상 유지 대비 장점 | 현상 유지 대비 단점 |
|---|---|---|---|
| 지금 P3(a/b)와 P5 설명만 정정 | 문서·기존 결과의 사후 보고 | 오해 제거, 동결 실행물 유지 | 전달 결함은 남음 |
| 동결 종료 후 P1/P2 수정 | reviewer·메타데이터·T·관련 검증 | 선언과 실제 전달의 불일치 해소 | 입력 증가·재측정 비용 |
| B′는 명시 실험 후보로만 보존 | plan 고정 attach, work 선택·manifest·render | work 입력 감소 가능 | plan 예산은 그대로; 경로 밖 공통 규칙 누락·선택 오차 가능. 현상 유지는 선택기 복잡도가 없음 |

**[코드 확인에 근거한 제안·효과 미확인]** P3(d)·P4 즉시 구현은 보류한다. 전문가 관점에서 특히 빠진 것은 참조 내용 변경의 T 결속, 관측의 출처·세대별 귀속, 과제 단위 통계와 검정력이다. 또한 동결 바이너리를 계속 쓰면서 별도 개발하는 것은 가능하지만, 수정본을 같은 Stage C에 투입하면 종료 조건에 걸린다. ([설계:705](docs/design/agent-flow-v2-design.md:705))

**미확인:** 54건·전체 저장소 전수 검증, S5 원자료 재집계, 실제 provider 도달·파일 읽기·캐시 효과·20개 실사용 성능. 파일 수정·빌드·네트워크·저장소 코드 실행은 하지 않았으며, 금지된 `references/`는 열람하지 않았다.
