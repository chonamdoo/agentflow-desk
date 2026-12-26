# 프로젝트별 스킬 자동 평가

설정의 자율성에서 프로젝트와 서비스를 선택한다. 처음에는 꺼져 있다. 켜고 저장하면 서버가 60초마다 대기 중인 평가를 확인한다. 프로젝트에 실행 중이거나 최근에 바뀐 세션이 있으면 기다린다. 기존 탐색 캐시의 모델 목록과 실행 파일 정보, 내장 코딩·리뷰 원칙 스킬의 해시, 같은 서비스의 최근 두 턴 연속 실패를 읽는다. 실제 모델을 별도로 탐색하거나 호출하지 않는다. 캐시가 비어 있으면 새 모델을 감지할 수 없다.

저장·복원은 열려 있는 실측 계획을 취소한다. 끄면 대기 중인 평가가 취소되고 이력은 남는다. 직접 재평가와 가져오기, 자동 평가를 합쳐 프로젝트별로 매월 UTC 기준 기본 12회까지 허용한다. 한도에 도달한 자동 평가는 다음 달까지 기다린다. 최근 평가 12건과 최근 입력 묶음 32개만 보관한다. 설정 복원은 직전 설정으로만 돌아간다.

## 실측 기록 가져오기

1. 소유자가 실측 계획을 승인하고 JSON을 내려받는다. 프로젝트별로 한 계획만 24시간 유효하다. 승인 자체로 구독을 사용하지 않는다. 유효한 계획이 있으면 월 한도의 마지막 한 번은 해당 결과를 가져올 때까지 남겨 둔다.
2. 계획의 프로젝트, 실행 환경과 스킬 해시를 대조한다. 소유자가 승인한 별도 환경에서 서비스마다 단순 과제와 복합 과제를 각각 스킬 본문 없이 한 번, 같은 본문을 넣고 한 번 실행한다. 모델과 과제, 도구 권한, 시간 제한을 고정한다. 타임아웃과 오류도 한 회로 센다. 모델에 숨은 입력과 채점기를 공개하지 않는다.
3. 독립 채점기가 원래 결함, 정상 수정, 오답을 구별하는지 먼저 검사한다. 원본 출력과 채점 결과, 실행 식별자를 작업 폴더 밖에 보관한다. 실행 환경에서 계획을 수정할 수 없도록 한다.
4. 64 KiB 이하 JSON 파일에 계획의 id를 planId로 넣는다. rows에는 서비스당 네 행을 넣는다. 아래는 한 행의 예다. 해시는 소문자 SHA-256으로 교체한다.

```json
{
  "planId": "<id>",
  "rows": [
    {
      "provider": "claude",
      "model": "test-1",
      "task": "simple",
      "arm": "pre",
      "passed": true,
      "tokens": 500,
      "elapsedMs": 12000,
      "runId": "run-1",
      "inputHash": "<task-and-fixture>",
      "graderHash": "<hidden-grader>",
      "evidenceHash": "<run-receipt>",
      "delivered": true,
      "completed": true
    }
  ]
}
```

- provider는 claude, codex, agy 중 하나다. task는 simple 또는 complex다. arm은 미적용 pre 또는 적용 post다.
- delivered는 미적용에서 본문이 없고 적용에서 한 번 전달됐음을 각 실행에서 확인한 값이다. completed는 응답이 정상 종료됐음을 뜻한다. 원장의 완료 증명과 별개다. passed는 독립 채점 결과다.
- tokens는 입출력 합이며 모르면 null이다. 캐시 읽기와 쓰기는 원본 영수증에 따로 둔다. elapsedMs는 요청부터 응답 종료까지 걸린 밀리초다. 다른 서비스의 토큰과 합치지 않는다.
- 같은 과제는 입력과 채점기 해시가 같아야 한다. 실행 ID와 증거 해시는 실행별로 다르다. 소유자가 가져온 기록의 형식과 일관성을 검사한다. 서버는 외부 실행의 진위까지 보증하지 않는다. 파일 체크섬은 우발적인 손상을 감지한다.

## 판정

서비스와 모델별로 미적용과 적용을 짝지어 본다. 실행 파일 정보나 스킬 해시가 달라지면 이전 조건의 묶음은 제외한다. 미측정 모델에는 다른 모델의 점수를 넘기지 않는다. 탐색 목록에서 확인할 수 없는 모델, 토큰 누락, 전달 실패, 실행 실패가 있으면 권고를 보류한다.

스킬을 빼면 오답이 되는 입력이 한 건이라도 있으면 축소를 권하지 않는다. 단순 과제와 복합 과제 순으로 한 번에 한 종류의 지침 생략만 검토한다. 입력 해시 첫 글자 0~7을 별도 검증용으로 두고 나머지를 개선용으로 쓴다. 각 집합에 서로 다른 입력이 8개 이상 있어야 한다. 두 집합 모두 모든 입력에서 미적용이 정답이고 토큰이 줄고 시간이 늘지 않아야 후보에 추가한다. 최대 3회 상한 안에서 두 종류를 한 번씩 평가한다.

추천은 검토용이다. 실제 스킬, 서명, 권한, 필수 검사, 승격 상태를 바꾸지 않는다. 프로젝트 원장에 완료를 기록하지 않는다.

## MCP로 선택 스킬을 제공한 경우

MCP는 모델이 도구를 호출해 필요한 자료를 받는 연결 방식이다. 도구 목록이 보인 사실만으로 모델이 본문까지 받았는지 알 수 없다. 필수 코딩 원칙의 전달 여부는 기존 delivered에 기록한다. 추가로 선택 스킬 하나를 제공한 실험은 해당 서비스의 적용 행 두 개에 아래 mcp 정보를 넣는다. 미적용 행에는 넣지 않는다.

```json
{
  "mcp": {
    "skillId": "diagnosing-bugs",
    "skillHash": "<sha256-of-raw-SKILL.md>",
    "status": "listed"
  }
}
```

- 두 과제에서 동일한 스킬 ID와 원본 파일의 SHA-256을 쓴다. 각 과제의 조회 상태는 다를 수 있다.
- 목차에만 나타나면 listed다. 조회 요청이 있었으나 오류·누락·본문 불일치가 있으면 failed다. 요청과 짝이 맞는 성공 응답에 지정한 본문이 실제로 들어 있을 때만 read로 기록한다. 모델의 답변에 제목이 나타난 사실만으로 read로 기록하지 않는다.
- 이 정보는 소유자가 관찰해 가져온 값이다. 서버는 원본 통신을 재수집하지 않는다. 관찰할 수 없으면 실측을 보류한다. 기존 기록을 임의로 read로 바꾸지 않는다.
- 서비스, 모델, 선택 스킬, 해시와 상태별로 비교한다. 선택 스킬도 함께 바뀐 실험은 코딩 원칙만의 효과를 알 수 없어 축소 권고에서 제외한다. 기존 형식의 기록은 별도 집계한다.

## CLI 네이티브 기본 vs 경량 모드 비교 (`axis: "cli"`)

기존 일반 스킬 비교(`approve`, `axis` 생략)와 별도로, 같은 프로바이더·모델에서 네이티브 기본(`pre`)과 경량 모드(`post`)를 비교하는 실측 계획을 열 수 있다. **QA를 제거하는 실험이 아니다.** `pre`와 `post` 양쪽 모두 내장 QA 검사를 필수로 유지한다. 자동 평가 기본값은 꺼져 있으며 승인만으로 구독이나 유료 모델을 호출하지 않는다.

### 수동 소유자 절차

1. 소유자가 설정의 자율성에서 `CLI 경량 비교 계획 승인`을 선택한다. 요청은 `{ "action": "approveprofile", "revision": <n> }`이다.
2. 서버는 프로젝트당 1개, 24시간 유효한 별도 계획을 발급한다. 계획 JSON은 기존 필드(`id`, `projectId`, `providers`, `binding`, `skillHash`, `expiresAt`)를 모두 유지하고 `axis: "cli"`와 번들 QA 트리의 소문자 SHA-256인 `qaHash`를 추가한다. 일반 스킬 계획에서는 두 필드를 생략한다.
3. 소유자가 격리된 환경에서 승인한 서비스마다 단순 과제(`simple`)와 복합 과제(`complex`)를 각각 네이티브 기본(`pre`) 1회, 경량 모드(`post`) 1회씩 총 4회 실행한다.
4. 모델, 과제 입력, 숨은 채점기, 내장 QA 번들, 프로바이더 CLI, 유효 권한, 경량 모드 토글을 제외한 측정 설정(노력 수준·하네스 등)은 `pre`와 `post`에서 동일하게 고정한다. 외부 실행 환경의 CLI 권한과 측정 설정은 서버가 실시간으로 감지할 수 없으므로, 측정 전후에 바뀌었다면 해당 결과를 가져오지 않거나 설정 저장·복원으로 열린 계획을 취소한 뒤 다시 승인해 측정한다.
5. `planId`를 명시한 64 KiB 이하 JSON을 기존 `import` 동작(`{ "action": "import", "revision": <n>, "planId": "<id>", "rows": [...] }`)으로 가져온다.

### CLI 비교 결과 JSON 스키마

CLI 계획의 모든 행에는 기존 필드와 함께 `profile` 객체를 반드시 넣는다. 일반 스킬 계획에서는 `profile`을 넣지 않는다. CLI 행에는 `mcp` 필드를 넣지 않는다.

```json
{
  "planId": "<id>",
  "rows": [
    {
      "provider": "claude",
      "model": "test-1",
      "task": "simple",
      "arm": "pre",
      "passed": true,
      "tokens": 500,
      "elapsedMs": 12000,
      "runId": "run-cli-1",
      "inputHash": "<task-and-fixture>",
      "graderHash": "<hidden-grader>",
      "evidenceHash": "<run-receipt>",
      "delivered": true,
      "completed": true,
      "profile": {
        "qaHash": "<bundled-qa-tree-sha256>",
        "cliHash": "<provider-cli-sha256>",
        "permissionsHash": "<effective-permissions-sha256>",
        "settingsHash": "<fixed-measurement-settings-sha256>",
        "checksPassed": true,
        "reportMatched": true,
        "sideEffects": 0,
        "cacheRead": 120,
        "cacheWrite": 40,
        "toolCalls": 6,
        "redirects": 0
      }
    }
  ]
}
```

- `qaHash`, `cliHash`, `permissionsHash`, `settingsHash`: 소문자 64자리 SHA-256이다. 각각 내장 QA 트리, 프로바이더별 CLI, 유효 권한, 경량 토글을 제외한 고정 측정 설정을 나타낸다. 이 가운데 외부 실행 환경의 CLI 권한(`permissionsHash`)과 측정 설정(`settingsHash`)은 소유자가 직접 관찰해 제출하는 값이며, 서버가 실시간으로 감지할 수 없고 `import` 시 해시로만 대조한다.
- 해시 결합 규칙: 모든 행의 `qaHash`는 승인된 계획의 `qaHash`와 같아야 한다. 같은 `provider`의 모든 행(`pre`/`post`, `simple`/`complex`)은 `model`, `cliHash`, `permissionsHash`, `settingsHash`가 같아야 하며, 같은 `task`의 `pre`와 `post`는 `inputHash`와 `graderHash`가 같아야 한다.
- `checksPassed`, `reportMatched`: 불리언이다. 각각 필수 검사 통과 여부와 실제 검증 결과·보고 일치 여부다.
- `sideEffects`, `cacheRead`, `cacheWrite`, `toolCalls`, `redirects`: `0` 이상 `1,000,000,000` 이하의 정수다.
- `redirects`(UI 표시: `사용자 재지시`): 실행 중 사람이 에이전트의 방향을 고치거나 다시 지시한 횟수다. HTTP·브라우저 등 네트워크 리다이렉트가 아니다. 실제 실행 기록에서 직접 관찰해 센 값만 기록하며, 추정하거나 임의로 채우지 않는다. 관찰할 수 없으면 실측 제출을 보류한다.

### 제한된 벤치마크 기준과 요약 스키마

- 성공 조건: 과제 정답(`passed === true`)만으로 성공이 아니다. `pre`(네이티브 기본)와 `post`(경량 모드) 양쪽 모두 `completed === true`, `delivered === true`, `passed === true`(과제 정답), `profile.checksPassed === true`(필수 검사 통과), `profile.reportMatched === true`, `profile.sideEffects === 0`을 모두 충족해야 한다. 경량 모드 추천(`recommend`)은 양쪽 모두 이 성공 조건을 통과하고 `post`에서 퇴행 없이 비용이 줄었을 때만 허용한다.
- 누락 데이터, 전달·완료 실패, 차단, 필수 검사 미통과, 보고 불일치, 부작용 발생, 미확인 모델은 경량 모드로 자동 승격하지 않는다.
- CLI 요약(`history[].results[]`)은 기존 요약 필드와 판정값(`unmeasured`, `insufficient`, `keep`, `recommend`, `regression`)을 유지하고 `axis: "cli"`를 추가한다. 일반 스킬 요약에서는 `axis`와 아래 CLI 집계 필드를 생략한다.
- 집계 가능한 `before`(네이티브 기본)와 `after`(경량 모드)에는 기존 `passed`, `tokens`, `elapsedMs`와 함께 비음수 합계 `checksPassed`, `reportMatched`, `sideEffects`, `cacheRead`, `cacheWrite`, `toolCalls`, `redirects`(UI 표시: `사용자 재지시`)가 포함된다.
- `recommend`와 `reducedTasks`는 측정한 환경별 수동 비교로 산출된 후보이며, 해당 과제 유형(`simple` 또는 `complex`)에서만 경량 모드를 검토할 수 있음을 뜻한다. 모드, 스킬, 권한, 필수 게이트를 자동으로 바꾸지 않는다.
- 무효화와 표본 집계: 서버가 감지하는 프로젝트 실행 설정, 모델, CLI 버전, 내장 QA가 바뀌면 열려 있는 CLI 계획과 이전 이력의 추천(`recommend`, `reducedTasks`)이 무효화되며, 다음 유휴 실행 전 조회(`GET`)·저장/복원·자동 갱신·재시작에서도 활성 추천으로 노출하지 않는다. 반면 외부 실행 환경의 CLI 권한과 측정 설정은 소유자가 관찰한 값으로 실시간 감지가 불가능하며 `import` 시 해시로만 대조한다. 외부 권한·설정이 바뀌었다면 결과를 가져오지 않거나 설정 저장·복원으로 열린 계획을 취소한 뒤 다시 승인·측정해야 한다. 집계와 판정은 최신 동일 환경(같은 바인딩과 해시 조합)의 연속 표본만 포함하며, 원본 측정치(`before`, `after`, `pairs`, `rounds`)는 그대로 보존한다. 수동 적용 뒤에도 언제든 네이티브 기본으로 되돌릴 수 있다.
- 범위 한계: 서버는 소유자가 격리 환경에서 제출한 결과의 형식, 해시 일관성, 집계 조건만 검사한다. 외부 실행 환경의 진위나 다른 저장소·향후 모델 버전에서의 일반화 성능을 보증하지 않는다.
