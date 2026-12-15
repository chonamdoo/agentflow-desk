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
