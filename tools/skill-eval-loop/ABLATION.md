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
