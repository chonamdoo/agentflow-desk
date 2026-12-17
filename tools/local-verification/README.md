# 로컬 검증 결과 읽기

`git af-verify metrics`는 서명된 로컬 기록을 읽는다. 모델을 호출하거나 GitHub와 원장을 변경하지 않는다.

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
