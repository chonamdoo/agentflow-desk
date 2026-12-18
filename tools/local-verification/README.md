# 로컬 검증 결과 읽기

`git af-verify metrics`는 서명된 로컬 기록을 읽는다. 모델을 호출하거나 GitHub와 원장을 변경하지 않는다. 집계와 권고는 검증 통과에 영향을 주지 않는다. 설치와 검증, 완료 확인은 [Factory 로컬 검증](../../docs/qa/factory-readiness.md)을 따른다.

```sh
git af-verify metrics
git af-verify metrics record 123 approval,redirect 456/r10
git af-verify metrics record 124 none none
```

두 번째 명령은 PR 123에 필수 승인과 재지시가 있었고 사람이 이슈 456과 회귀 시험 r10의 관계를 확인한 경우의 예시다. 한 PR의 분류를 다시 입력하면 마지막 관찰로 교체한다. 검토 커밋이나 라운드가 바뀌면 이전 관찰을 집계에서 제외한다.

- 행동 종류는 필수 승인 `approval`, 맥락 보완을 위한 재지시 `redirect`, 제품 결정 `choice`, 복구 `recovery`다. 여러 값은 쉼표로 구분한다. 사건도 `이슈/시험` 쌍을 쉼표로 구분한다.
- `none`은 없음을 확인한 경우다. `unknown`은 관찰하지 못한 경우다. 관찰하지 않은 PR은 해당 비율의 분모에서 제외한다. 분모가 0이면 비율은 `null`이다.
- `reviewedAgain`은 두 번 이상 검토를 마친 PR 비율이다. `verified`는 마지막 검증에 성공한 PR 비율이다. `humanIntervention`, `requiredApproval`, `redirection`은 해당 행동을 한 번 이상 관찰한 PR 비율이다. 필수 승인은 재지시와 별도로 센다.
- `inRecurringGroup`은 같은 이슈와 시험 쌍을 두 PR 이상에서 확인한 그룹에 속하는 PR 비율이다. 최초 사례를 포함한다. `candidates`는 사람이 원인을 대조할 후보이며 자동으로 배포하지 않는다. 이 통계에는 Factory의 실제 실행별 재발률과 다른 분모를 사용한다.

비교할 때는 같은 기간 길이와 같은 종류의 작업을 사용한다. 최초 도입 직후에는 줄어든 정도를 판단할 수 없다.

`recurrence`는 확인한 PR 중 더 작은 번호의 PR에 같은 이슈와 시험 쌍이 이미 있었던 비율이다. 한 PR에 이 쌍이 여러 개 있어도 한 번만 센다. PR 번호는 등록 순서를 뜻하며 실제 장애 발생 순서를 보장하지 않는다.

## 작업별 관찰과 개선 권고

`humanIntervention`은 네 행동 중 하나라도 있었던 PR, `recovery`는 복구가 있었던 PR의 비율이다. 종류별 유무만 남기므로 한 PR 안의 반복 횟수는 알 수 없다. 지시문이나 대화 원문은 넣지 않는다.

`tasks`는 PR 번호순이다. `observation`은 마지막 검토 커밋과 라운드에 맞으면 `current`, 그 뒤 바뀌었으면 `stale`, 기록이 없으면 `missing`이다. `stale`은 다시 기록한다. `actions`와 `incidents`의 `null`은 0회가 아니라 미확인이다. `incidents`의 `[]`는 없음을 확인한 경우다.

`recommendations`는 서로 다른 PR 두 개 이상에서 확인한 반복만 담는다. `priority` 1이 가장 높다. 반복 사건이 먼저이고, 각 종류 안에서는 PR 수가 많은 쪽이 먼저다.

| `kind` | 사람이 할 일 |
|---|---|
| `recurring_incident` | `prs`의 공통 원인을 대조하고 `pair`의 회귀 시험을 보강한다 |
| `repeated_recovery` | 복구가 필요했던 원인을 찾아 없앤다 |
| `repeated_redirect` | 작업 지시에서 빠진 맥락을 정본 지침에 보완한다 |

`frequency`의 분모는 반복 사건이면 사건을 확인한 PR 수, 나머지는 행동을 관찰한 PR 수다. `intervention`은 `prs` 중 행동을 관찰한 PR에서 재지시나 복구가 있었던 비율이다. 권고가 비어 있어도 문제가 없다는 뜻은 아니다. `unknownActions`와 `unknownIncidents`를 함께 확인한다.

## 추가 QA 선택 비교 (shadow)

변경 범위로 고른 추가 검사를 기존 필수 검사와 나란히 기록한다. 기록만 하며 추가 검사를 실행하지 않는다. 검증 통과, `check`, `complete`, `merge`의 판정에 쓰지 않는다. 모델과 네트워크를 쓰지 않는다.

```sh
node tools/local-verification/qa-shadow.mjs compare origin/main HEAD
node tools/local-verification/qa-shadow.mjs compare origin/main HEAD --final --evidence /absolute/folder
node tools/local-verification/qa-shadow.mjs replay /absolute/folder/shadow-ID.json
```

- `compare`는 두 커밋의 공통 조상부터 대상 커밋까지 읽는다. 커밋하지 않은 변경은 포함하지 않는다. 기본은 구현 중 확인용 `local-feedback`이며 무거운 검사를 최종 단계로 미룬다. `--final`은 검증기와 같은 기준으로 비교한다.
- `--explicit-qa`는 사용자가 QA를 요청한 경우다. `--dev-check-log FILE`은 `tools/dev-check.py`의 표준 오류 로그에서 계획한 작업과 실제 `wait_s`, `run_s`를 읽는다. 측정값이 없으면 `null`이다.
- 파일은 `--evidence`로 지정한 기존 폴더에만 남긴다. 패치 원문은 기록하지 않고 해시만 남긴다. 경로 이름은 남는다.
- `id`는 커밋, 변경 내용, 기존 검사, 규칙 파일 해시와 선택 결과로 만든다. 같은 값이면 Claude, Codex, AGY에서 같은 `id`가 나온다. `replay`는 다시 계산해 다르면 종료 코드 1과 바뀐 항목을 낸다.
- `blocked`는 선택 규칙이 범위를 확정하지 못했다는 관찰값이다. 병합을 막지 않는다.

### 검증 실행에서 함께 기록하기 (기본 꺼짐)

**기본 적용은 보류 상태다.** 이슈 #1928의 보류 기준은 추가 지연 p95 100ms 초과 또는 근거 부족이다. 지금은 둘 다 해당한다.

- 별도 프로세스의 중앙값은 사례별로 225ms와 416ms였다(각 7회, 부하가 있던 Mac 한 대). p95를 확정할 표본은 아니지만 중앙값부터 100ms를 넘는다.
- 실제 모델 비교에서는 일부 실행이 차단 판정을 받았다. 시간, 비용, 토큰이 줄었다는 근거는 없다.

기록이 필요한 로컬 실행에서만 직접 켠다.

```sh
AF_QA_SHADOW=1 git af-verify 123
```

- 값이 정확히 `1`일 때만 켠다. 값이 없거나 `0`, `true`처럼 다르면 프로세스를 시작하지 않고 안내도 내지 않는다. `check`, `complete`, `merge`, `metrics`, `install`에서는 `1`이어도 실행하지 않는다.
- 필수 검사는 켜든 끄든 같다. 검증기는 이 변수를 지운 뒤 필수 검사를 시작한다. 결과는 통과 판정, 종료 코드, 표준 출력, 서명된 이력에 들어가지 않는다.
- 검증 계획을 확인한 실행만 대상이다. 필수 검사 결과를 정하고 잠금을 푼 뒤 별도 프로세스로 시작한다. 검증이 실패해도 기록한다. 요약 한 줄은 표준 오류에, 상세 기록은 설치 폴더의 `shadow/`에 남긴다.
- 별도 프로세스의 한도는 실행 5초, V8 힙 256MB, 표준 출력 16KiB다. 환경 변수는 `PATH`와 `HOME`만 넘긴다. 시간이나 출력 한도를 넘거나 중단 신호를 받으면 자식까지 종료하고 `Shadow QA unavailable`을 표시한다. 켠 실행의 종료는 최대 약 5초 늦어질 수 있다.
- 힙 한도는 힙 밖의 버퍼를 제한하지 않는다. 검증기 자체가 `SIGKILL`로 종료되면 5초 한도도 적용되지 않는다.

설치는 `qa-scope.mjs`와 `qa-shadow.mjs`의 해시를 필수 파일과 같은 서명에 별도 항목으로 고정한다. 두 파일은 선택 항목이다. 읽거나 놓을 수 없으면 `Shadow QA not installed`를 표시하고 나머지를 설치한다. 켠 실행에서 해시가 다르거나 이전 설치본이면 시작하지 않고 `Shadow QA unavailable: shadow_integrity_mismatch`를 표시한다. 검토한 커밋에서 재설치하면 복구된다. 위의 `compare`와 `replay`는 이 설정과 관계없이 쓸 수 있다.

### 선택한 검사와 실제 결과 대조

[추가 검사 실행 절차](qa-run.md)를 따라 신뢰하는 로컬 실행기를 연결한다. 성공 응답만으로는 실행을 증명할 수 없다. 대상 커밋, 관측값, 실행 건수와 증거를 함께 확인한다. 지침 적용 여부는 [QA 재생 도구](../skill-eval-loop/qa-behavior-replay.mjs)에서 따로 확인한다.

[비용 비교 도구](../skill-eval-loop/qa-behavior-metrics.mjs)로 같은 조건의 작업만 비교한다. 구현에 쓴 사례와 별도 평가 사례를 구분한다. 채점 기준이 바뀌면 두 버전의 결과를 같은 기준으로 다시 평가한다. 제공자가 사용량을 보고하지 않은 경우에는 토큰 절감률을 계산하지 않는다.
