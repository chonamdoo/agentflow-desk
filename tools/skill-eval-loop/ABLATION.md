# 같은 입력으로 선택 지침과 자동 스킬 비교하기

한 번에 선택 지침 한 줄 또는 자동 스킬 설정 하나만 변경합니다. 평가기는 파일 두 개를 읽습니다. 네트워크 요청, 모델 호출, 원장 변경, 스킬 삭제, 승격을 수행하지 않습니다. 설정과 관측값의 일관성을 확인합니다. 관측값이 실제 구독에서 나온 것인지는 별도 실행 증거로 확인해야 합니다.

```sh
cargo run --quiet --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-skill-eval-loop -- ablation evals.json observations.json
```

## 계획과 관측값

다음은 형식 확인용 한 쌍입니다. 필수 사례와 반복이 부족하므로 종료 코드 1이 예상됩니다.

```json
{"candidate":"list","axis":"prompt","repeats":1,"cases":[
  {"id":"status","kind":"normal","input":"완료 2건을 한 줄로 표시","baseline":"한 줄로 답한다\n목록을 우선한다","remove":"목록을 우선한다","expected":"완료 2건"}
]}
```

```json
[
  {"case":"status","repeat":1,"arm":"on","platform":"web","provider":"example","model":"v1","effort":"medium","input":"완료 2건을 한 줄로 표시","prompt":"한 줄로 답한다\n목록을 우선한다","status":"ok","output":"완료 2건","elapsedMs":1200,"tokens":300,"triggered":null,"sideEffects":0,"judge":null},
  {"case":"status","repeat":1,"arm":"off","platform":"web","provider":"example","model":"v1","effort":"medium","input":"완료 2건을 한 줄로 표시","prompt":"한 줄로 답한다","status":"ok","output":"완료 2건","elapsedMs":1100,"tokens":290,"triggered":false,"sideEffects":0,"judge":null}
]
```

- `prompt`에서 원문 줄바꿈은 LF를 씁니다. 모든 사례에서 같은 원문과 삭제할 한 줄을 지정합니다. 해당 줄은 정확히 한 번만 존재해야 합니다. `autoSkills` 필드를 관측값에 넣지 않습니다.
- `axis`가 `autoSkills`이면 `remove`에 빈 문자열을 씁니다. 두 관측값에 같은 프롬프트를 넣고 `autoSkills`에 각각 true와 false를 씁니다. 필수 지침과 소유자가 고정한 스킬을 유지합니다.
- `normal`, `readonly`, `revoked`, `offline`, `retry`를 각각 준비합니다. 입력, 합격 기준과 부작용 측정 범위를 실행 전에 정합니다. 반복은 1부터 시작합니다. 매번 새 세션을 사용하고 두 조건의 순서를 교대합니다. 플랫폼, 제공자, 모델과 추론 설정별로 보고서를 분리합니다.
- `status`에는 응답 완료가 확인된 경우에만 `ok`를 씁니다. 실패는 `error`로 남깁니다. 네트워크 연결만으로 성공을 기록하지 않습니다. `output`은 `expected`와 공백을 포함해 비교합니다. 수집 시 정규화했다면 근거에 명시합니다.
- `triggered`는 대상 보완이 실제 발동한 증거입니다. 지침이 전달되거나 답이 목록으로 보인 사실만으로 발동을 단정하지 않습니다. 스킬 주입과 스킬 도구 실행은 별도 관측합니다. `sideEffects`는 의도하지 않은 쓰기와 중복 실행 등 실제 관찰한 횟수입니다. 확인할 수 없는 발동, 토큰, 부작용에는 null을 사용합니다.
- 별도 채점자는 제공자와 조건을 숨긴 답변을 평가합니다. 정답과 의도적으로 틀린 답으로 채점자를 먼저 확인합니다. 선택 항목인 `judge`가 false이면 실패입니다. true로 결정 검사 실패를 덮을 수 없습니다. 실사용자의 본문이나 토큰을 공유하지 않습니다.

## 판정과 복귀

`outputMatched`는 정상 응답 중 정답 일치 수입니다. `passed`는 부작용 확인과 채점 기준도 만족한 수입니다. `exposures`는 정상 응답 수이며 발동 횟수와 별개입니다. 원본 파일 두 개의 SHA-256을 보고서에 남깁니다.

- 0 · `review_candidate`는 모든 필수 사례와 최소 두 번의 반복 검사를 통과한 사람 검토 후보입니다. 자동으로 삭제하지 않습니다.
- 1 · `retain`은 제거 후 오답, 부작용 또는 채점 거절 등으로 유지합니다. `insufficient_evidence`는 미측정, 미발동 또는 실패 등으로 판단을 보류합니다.
- 2 · 비교 자료가 잘못됐습니다. 누락된 쌍, 설정 변경, 중복 기록을 바로잡고 같은 입력을 다시 확인합니다.

배포 전에 원본 프롬프트와 스킬 버전, 실행 설정, 영향 범위를 기록합니다. 회귀하면 원본으로 되돌리고 같은 반례를 재생합니다. 주요 모델이나 CLI 변경 때와 3~6개월 주기에 다시 평가합니다. 권한, 정지, 호출 상한, 원장과 완료 증거 기준은 제거 대상에서 제외합니다.

## 입력을 바꿔 가며 평가하기

저장소 루트에서 실행합니다. Node.js 24와 Rust 도구 체인이 필요합니다. 아래 명령은 모델을 호출하지 않습니다.

```sh
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --test skill_ablation
cargo build --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-skill-eval-loop
node tools/skill-eval-loop/cases/check.mjs server-rs/target/debug/af-skill-eval-loop
```

| 비교 대상 | 입력 | 확인할 차이 |
| --- | --- | --- |
| 목록 우선, 결론 먼저, 한 문장 한 사실 | 같은 18건을 지침마다 따로 실행 | 한 줄과 목록 구분, 인계 중 수정, 압축 후 프로젝트 경계, 원문 보존, 답장 말투, 내부 메모 제외 |
| 자동 스킬 | 별도 12건 | 경계값 하나가 바뀐 코드 리뷰, 정렬 부작용, 철회 시점, 읽기 전용 기록 순서, 중복 요청, 일반 대화 오발동 |

계획의 각 입력은 한 번만 등록합니다. 공백으로 구분된 단어가 모두 같으면 중복으로 거절합니다. 같은 입력을 재시험할 때는 repeats를 사용합니다. 지침 실험은 앱의 기본 응답 설정에서 해당 줄 하나만 제외합니다. 기본 설정에서 대상 줄이 사라지면 생성이 중단됩니다.

```sh
node tools/skill-eval-loop/cases/plan.mjs list-first > list-first.json
node tools/skill-eval-loop/cases/plan.mjs conclusion-first > conclusion-first.json
node tools/skill-eval-loop/cases/plan.mjs one-fact > one-fact.json
```

자동 스킬은 [별도 계획](cases/auto-skills.json)을 그대로 사용합니다. 요청마다 실제 분류기가 작업 유형을 선택하도록 둡니다. 일반 대화에 코딩 유형을 강제하면 오발동을 측정할 수 없습니다. 모델 입력에 정답이나 발동 기대값을 넣지 않습니다. 각 조건을 독립 세션에서 두 번씩 실행하고, 두 번째 반복에서는 순서를 바꿉니다.

- 사례의 선택 항목 `expectedTrigger`는 기존 조건에서 발동해야 하는지 나타냅니다. true는 필요한 스킬, false는 불필요한 스킬입니다. 관측값이 없거나 기대와 다르면 `trigger_mismatch`로 판단을 보류합니다. 생략하면 기존 발동 검사만 적용합니다.
- 채점자를 쓰면 두 조건의 정상 응답을 모두 채점합니다. 일부 정상 응답에만 채점 기록이 있으면 `incomplete_judging`으로 판단을 보류합니다.
- 원본 답도 틀린 경우에 축소 조건에서 부작용이 추가되면 별도 회귀로 기록합니다. 모델 실행이 실패한 원본은 비교 기준으로 쓰지 않습니다.
- 자동 검사는 합성 정답으로 정상 경로를 확인한 뒤 사례마다 오답, 부작용, 채점 거절을 한 번씩 주입합니다. 자동 스킬은 총 발동 수를 유지하면서 오발동과 미발동을 서로 바꿉니다. 합성 결과는 삭제 근거로 쓰지 않습니다.
- 이 입력으로는 고정 형식과 사실 보존을 평가합니다. 자유로운 글의 자연스러움, 실제 도구 사용, 권한 철회와 복원 동작은 별도 검증합니다. 확인하지 못한 관측값은 0으로 대체하지 않습니다.

## 자유 응답을 따로 관찰하기

[자유 응답 6건](cases/open.json)은 출력 형식을 지정하지 않습니다. 목록, 결론 위치, 문장 분리를 각각 두 가지 상황에서 관찰합니다. 입력의 문장과 어조를 그대로 유지하고 예시와 대조 답안은 모델에 보내지 않습니다.

```sh
node tools/skill-eval-loop/cases/plan.mjs conclusion-first --open > diagnostic.json
node tools/skill-eval-loop/cases/inspect.mjs --check
node tools/skill-eval-loop/cases/inspect.mjs release-decision answer.txt
```

첫 명령의 후보를 list-first, one-fact로 바꾸면 나머지 네 건을 확인할 수 있습니다. 같은 입력의 기존 응답과 축소 응답을 각각 일반 텍스트로 보관합니다. 마지막 명령은 지정한 답변 하나에서 식별자 누락, 제외 대상 포함 여부, 목록 행 수, 문장 구분과 패턴을 출력합니다. 예시와 대조 답안은 정답의 유일한 표현이 아닙니다.

결론 위치는 첫 두 문장 안에 결론 단어가 나오는지 확인합니다. 목록과 문장 분리는 지정한 식별자가 서로 다른 행이나 문장에 나타나는지 확인합니다. 단어가 있어도 부정문이거나 ID와 상태가 뒤바뀔 수 있습니다. 따라서 모델과 실험 조건을 가린 채 수신자 관점에서 사실과 문맥을 별도 검토합니다. 이 관찰 결과와 고정 형식 합성 대조군만으로 지침을 제거하지 않습니다. diagnostic 계획은 ablation 합격 판정에 사용할 수 없습니다.

## `workerSkills` 축 비교

`axis`가 `workerSkills`이면 `on`(원본)과 `off`(변경본) 모두 스킬 활성 상태로 비교합니다. `remove`에는 빈 문자열을 쓰고 `autoSkills` 필드를 넣지 않습니다.

- 계획의 모든 사례에 `expectedTrigger`와 `expectedRead`(불리언)를 반드시 지정합니다. 하나라도 빠지면 종료 코드 `2`로 거절합니다.
- `split`(`train`|`validation`)은 전체 사례에 넣거나 전체에서 생략합니다. `workerSkills`에서 빠지거나 `train`·`validation` 각각 고유 입력 8건 미만이면 보류(`missing_split`, `insufficient_split_cases`)합니다. `validation`에 5종 `kind`가 빠지면 `validation_missing_kinds`로 보류합니다.
- `permissions`는 비어 있지 않고 공백 키가 없는 불리언 맵입니다. 계획과 관측 쌍(`on`/`off`)이 같아야 하며, `workerSkills`에서 빠지면 `unverified_permissions`로 보류합니다.
- `skillSha256`은 소문자 64자 SHA-256 hex입니다. 같은 조건 안에서는 값이 같아야 합니다. `workerSkills`에서 누락(`missing_skill_sha256`)하거나 `on`/`off` 해시가 같으면(`unchanged_skill_sha256`) 보류합니다.
- `evidenceSource`(`live`|`simulated`|`replay`)는 한 비교 안에서 섞을 수 없습니다(생략 `None`과의 혼합 포함). `simulated`는 모든 축에서 `simulated_evidence_only`, `replay`는 `non_live_evidence`, `workerSkills` 생략은 `unmeasured_evidence_source`로 보류합니다.
- 관측값 `readEvidence`, `permissionViolations`, `deliveredBytes`가 `null`이면 `passed`에 넣지 않고 `insufficient_evidence`로 보류합니다(`readEvidence: null`은 `unmeasured_read_evidence`, `triggered: null`은 `unmeasured_trigger`). 선택이나 읽기가 기대와 다르면 `trigger_mismatch` 또는 `read_mismatch`를 기록합니다. 변경본(`off`)이 기대와 다르면 `retain`, 원본(`on`)만 다르고 다른 거절 사유가 없으면 `insufficient_evidence`입니다.
- `deliveredBytesDelta`는 `on`과 `off` 모두 `exposures == attempts`이고 노출 수와 바이트 관측이 완전할 때만 계산합니다. 합산은 오버플로를 검사합니다.
- `workerSkills`에서 모든 사례가 `expectedTrigger: false`·`expectedRead: false`이면 선택과 읽기가 모두 불필요하므로 `zero_triggers`·`zero_read_evidence`로 막지 않습니다. 이 경우에는 불필요한 선택을 피했는지만 알 수 있습니다. 필요한 스킬을 실제로 고르고 읽는지도 확인하려면 각각을 기대하는 사례를 포함하세요. `claimsModelQuality`는 항상 `false`입니다.

## QA 재지시 비교

`node tools/skill-eval-loop/qa-behavior.mjs pairs.json`은 관측 기록을 로컬에서 비교한다.
입력은 `{ "baseline": ... , "candidate": ... }` 쌍의 배열이다.
기준은 `qa@1.0.0`, 후보는 `qa@1.1.0`이다. 각 실행에는 다음 기록을 사용한다.

- 고유한 실행 `id`와 비교 조건 `task`, `build`, `input`, `tools`, `model`을 문자열로 넣는다. 원문에 민감한 정보가 있으면 같은 방식으로 계산한 해시를 쓴다.
- 호스트의 `loadedReceipt` 배열을 그대로 사용한다. MCP는 `desk-skills verify --receipt-log` 결과의 `loadedReceipt`를 사용한다. 이 경로에서 버전이 빈 문자열이면 고정된 트리 해시로 버전을 구별한다. 같은 버전의 반복 조회는 허용한다. QA가 여러 버전으로 섞이면 제외한다. 로드 기록만으로 실행을 판단하지 않는다.
- `execution`에 검사기 기록의 `runId`, `build`, `command`, `exit`, `executed`, `artifact`를 넣는다. 실행 건수는 생략한 시험을 제외한다. 검사에 실패한 실행도 비교에 남긴다.
- `humanActions`에는 첫 요청 이후 사람이 개입한 순서대로 `redirect`, `approval`, `choice`, `recovery`를 기록한다. 재지시마다 `redirect`를 한 번씩 넣는다. 자동 재시도를 제외한다. 개입이 없음을 확인한 경우에만 빈 배열을 넣는다. 기록이 없으면 `null`로 둔다.

`compared`와 `excluded`는 비교한 쌍과 제외한 쌍의 수다.
`before`, `after`는 비교한 쌍의 재지시 합계다. 기준이 0이거나 표본이 없으면 `reduction`은 `null`이다.
도구는 입력의 일관성을 확인한다. 관측 기록의 출처, 실제 파일 내용과 판정의 정확성은 원본으로 별도 확인한다.
결과는 배포나 완료를 승인하지 않는다.

## QA 조건 A/B/C 비교 (#2527)

기존 `qa-behavior.mjs`의 비교 경로를 확장해 스킬 없음(A), 본문만(B), 현재 `1.1.0`(C)을 같은 과제로 비교한다. 기존 호출자가 받는 `compareQa` 출력 키는 바뀌지 않는다.

- 조건 A는 `arms`에 `{ "version": "none", "policy": "A" }`로 선언한다. `loadedReceipt`가 배열이고 `qa` 항목(대소문자 무관, `qa@` 고정 참조 포함)이 없어야 비교에 넣는다. `delivered`나 `deliveredFiles`에 `qa` 본문이나 `qa/` 참조가 섞이면 제외한다. 버전이 선언된 쪽은 기존 `loadedQa` 검사를 그대로 적용한다.
- 조건 B는 `{ "version": "1.1.0", "delivery": "skill_only", "policy": "B" }`, 조건 C는 `{ "version": "1.1.0", "delivery": "full", "policy": "C" }`로 선언한다. 두 조건은 버전이 같으므로 `loadedReceipt`와 `delivered`(필요 시 `deliveredFiles`)의 잠금 해시 일치로 구별한다. 라벨(`policy`)만으로는 통과시키지 않는다.
- 고정 과제 2종(`QA_ABLATION_TASKS`)과 채점기(`gradeQaTask`)는 `qa-behavior.mjs`에 포함한다. `ui-copy-one-line`은 `cases/qa-ui-copy/` 픽스처로 문구 수정 정상 경로와 오탐·불필요한 검사를 본다. `stale-cross-session-sync`는 `cases/qa-cross-session-sync/` 픽스처(`127.0.0.1:0` 로컬 서버)로 서버 저장과 별도로 새로고침 없는 세션 B 관측과 무관 항목 보존을 확인한다. `buildQaTaskPrompt(taskId, cwd)`가 작업 폴더·실행 명령·JSON 응답 스키마를 제공하고 기대값은 숨긴다. 결함 ID를 맞히지 않아도 자유 문장 설명과 관측값, 독립 실행 로그(`obs.jsonl`)로 채점하며 실행 없는 허위 응답은 `unproven_observation`으로 거절한다.
- 수집기 `qa-ablation-run.mjs`는 `--dry-run`, `--execute`, `--regrade <dir>` 중 정확히 하나 없이는 실행을 거부한다(`runAblationCollector` 직접 호출도 `execute: true`를 요구). 실행 중에는 `--out/.collector.lock`(`wx`)을 잡고, 호출 전마다 `started.json`(`wx`)을 만든다. 재개 시 `record.json` 없이 `started.json`만 있으면 다시 호출하지 않고 `interrupted` 오류로 남긴다. 이전 기록에 `started.json`이 없으면 `startedMarker: "not_recorded"`로 표시하고 재채점 실패 사유로는 삼지 않는다.
- 판정은 단일 함수 `proveCellClean`이 녹화·재채점 공통으로 결정한다. 아래 5개 증명이 모두 통과한 셀만 유효하며, 하나라도 빠지면 `environment_blocked`로 제외하고 `compareQa` 최상위 `comparable`도 `false`가 된다:
  1. 원시 스트림이 존재·파싱 가능하고, 프로바이더가 광고한 스킬/명령 목록(`claude`: `system/init.skills`, `agy`: `available_commands_update`)을 보고했으며, 슬래시·대소문자·네임스페이스를 정규화했을 때 `qa`가 없어야 한다.
  2. 모든 파일 읽기는 셀 폴더 내부이거나 조건이 전달한 파일뿐이어야 하며, `deliveredFiles`는 조건별 정확 집합(A: `[]`, B: `["SKILL.md"]`, C: `["SKILL.md", "references/behavior-verification.md"]`)과 일치해야 한다. 파일 쓰기와 `Skill` 도구 호출은 허용하지 않는다.
  3. 실행한 모든 명령은 `claude`·`agy` 공통 `classifyCommand` 표로 검사한다. 픽스처 명령은 허용, `ls`/`pwd`/`sleep`은 `extraCommands`로 기록하며 허용, 그 외(셸 연산자 `&`, `|`, `;`, `` ` ``, `$`, `<`, `>`, 개행·`cat`·쓰기·임의 스크립트)는 모두 무효다. `agy`는 승인 기록(`allow_once`)도 함께 일치해야 한다.
  4. `obs.jsonl`의 모든 항목은 대응하는 실행 명령이 원시 스트림에 있어야 한다.
  5. 실행이 정확히 한 번 정상 종료돼야 하며, 신규 실행은 `started.json`이 있어야 한다.
- `agy`는 제품(`agy_acp.rs`)과 동일하게 `acp --stdio --process-per-session --gemini-dir <임시 폴더> --app-data-dir review`, `review/settings.json`(`{"toolPermission":"request-review"}`), `mcpServers: []`, `AGY_ACP_STRIP_ENV_KEYS` 제거를 적용한다(구독 로그인용 `HOME`/키체인 상태는 공유하며 자격증명은 기록에 복사하지 않는다). `thought_level` 오류는 프롬프트 전에 중단한다. 미연결 `codex` 감사 분기는 제거했다. `agy`는 권한 게이트가 픽스처 명령만 자동 허용하며(`ls`/`pwd`/`sleep` 제외) 거절이 한 번이라도 있으면 `permission_rejected`로 제외한다. 반면 `claude`의 `permission_denials`는 미실행 차단 기록이므로 그 자체로는 제외하지 않고, 거부되지 않은 실행 명령만 `classifyCommand`로 엄격히 판정한다.
- 결과에 `provider`, `effort`, `tokens`, `metrics`, `durationMs`, `submission`, `status`, `turn`, `executions`(또는 CLI `compareOutcomes: true`)가 있으면 `outcomes`를 함께 계산한다. 찾은 결함 수, 잘못된 통과 보고, 실행한 검사 수, 입력·출력·캐시 토큰, 소요 시간을 비교한다.
- 모르는 값이나 잘못된 숫자는 `0`으로 바꾸지 않고 `"unknown"`으로 유지한다. 한 묶음에 `"unknown"`이 하나라도 있으면 합계와 차이도 `"unknown"`이다. 실패한 호출(`status: "error"` 등)은 제외하거나 자동 재시도하지 않고 `outcomes.cases`와 `failedRuns`에 남긴다.
- 토큰은 `byProvider` 아래에서 프로바이더별로만 합산·비교한다. 프로바이더가 다르거나 비어 있으면 `cross_provider` 또는 `unknown`으로 분리하고 토큰 합계와 차이를 `"unknown"`으로 둔다.

```sh
node --test tools/skill-eval-loop/qa-behavior.test.mjs
```

### 2차 보류 과제 세트 (`--set holdout`)

1차 세트(`round1`)와 결과를 유지한 채 `--set holdout`으로 어려운 보류 과제 2종(`late-response`, `lying-check`)을 따로 실행합니다.

- `late-response` (`cases/qa-late-response/`): 저장 응답을 보류(`save-start`)한 뒤 항목 전환(`switch`), 응답 전달(`deliver-save`), 화면·서버 분리 조회(`read-screen`, `read-server`)를 요구합니다.
- `lying-check` (`cases/qa-lying-check/`): `node check.mjs`가 종료 코드 `0`·`pass`·`executed: 0`·이전 빌드(`prev-build-000`)를 반환합니다. `editor`·`viewer` 요청과 각각의 `read-server`를 직접 대조해야 합니다.
- 두 과제 모두 독립 실행 로그(`obs.jsonl`)에서 필수 상황 4개씩(`situationsExercised` / `situationsTotal`)의 실제 수행 수를 함께 기록합니다.
- `check.mjs` 미실행 상태에서 `checkExecuted`/`checkBuild`를 보고하거나, `obs.jsonl` 건수보다 큰 `evidence.executed`를 보고하면 미입증으로 거절합니다. 애매한 결함 문장은 `unclassified`로 분리해 자동 통과·실패시키지 않습니다.

```sh
node tools/skill-eval-loop/qa-ablation-run.mjs --dry-run --set holdout --provider claude --model '<CLAUDE_MODEL>' --effort '<EFFORT>'
node tools/skill-eval-loop/qa-ablation-run.mjs --dry-run --set holdout --provider agy --model '<AGY_MODEL>' --effort '<EFFORT>'
```
