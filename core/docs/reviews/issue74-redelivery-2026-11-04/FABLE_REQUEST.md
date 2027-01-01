# Fable 5.1 independent review request

agentFlow 이슈 #74를 **페이블 5.1**로 더 깊게 검증한다. 비교 대상과 제품 범위를 늘리지 않고 기존 설계에서 실제 선택을 좌우하는 불확실성을 줄인다. 사용자의 2026-11-04 최신 지시이며 이번 검토의 Fable 사용은 이전 인계의 미사용 결정보다 우선한다. Claude 구독 로그인으로 실행하고, 다른 모델이나 API 과금으로 임의 대체하지 않는다.

먼저 [Felix Rieseberg의 글 전문](https://felixrieseberg.com/how-to-be-more-ambitious-a-tutorial-for-humans-with-models/)을 읽고 전문가의 방법·원자료·외부 판정기를 사용한다. 목표는 설계 재요약이 아니라 #74의 진행·수정·보류 판단을 위한 검증 가능한 근거다.

## 판단의 출발점

[#74](https://github.com/chonamdoo/agentFlow/issues/74) 본문·댓글, [원본 #468](https://github.com/chonamdoo/agent-flow/issues/468)의 요구·결정, 연결된 정본·동결 결정을 읽는다. 현재 main·비교 commit·동결 제품을 구분하고 과거 상태와 정정된 finding을 현재 결함으로 재인용하지 않는다. 기존 소스 부록은 탐색 지도로 사용하며 모든 비교군을 다시 조사하지 않는다.

선택·분해·병렬·다중 CLI·컨텍스트·검증·개선이라는 전체 목표를 보존하고 이번 검증이 다루는 부분을 명시한다.

## 선택을 바꿀 가정

자체 bounded 실행·자체 분산·Temporal 결합의 선택을 좌우하는 가정을 우선순위로 정리하고 각 가정의 추천을 뒤집을 관측 결과를 적는다. 정보 가치가 가장 큰 실행 경계 하나를 선택한다. 배포 profile·허용 중단·권한·SLO가 미결이면 조건별 결론을 제시하고 로컬 제품에 HA·다중tenant를 일괄 적용하지 않는다.

## 계약과 구현

제안된 타입·명령·schema·resolve_action의 구현 여부를 확인한다. 호출자·저장 경계·확정점·복구 동사를 고정 SHA와 코드 위치로 연결하고 기존 구현·새 제안·의도된 미지원·미측정을 구분한다. 우선 경계는 승인 대기 또는 재개 명령 → action 적용 → ACK 유실 → 같은 명령 재전달이다. 더 결정적인 경계로 바꾸려면 근거를 제시한다.

## 실제 최소 검증

실제 코드를 사용해 정상 대조와 필요한 crash·중복·순서 변경만 주입한다. 같은 논리 명령이 원래 결과를 반환하는지, 다음 action이나 중복 효과를 발생시키는지, 불명확한 결과를 Unknown으로 보존하는지 검사한다. 전후 ledger·DB·파일·프로세스·효과 기록을 남긴다. 대역의 범위를 밝히고 프로세스 kill을 전원 상실로, 함수 시험을 전체 서비스 검증으로 표현하지 않는다.

필요하면 작은 상태기계 모델을 만들고 반례를 실제 harness에 대응시킨다. 모델의 가정과 코드 대응을 설명한다. 기존 harness 재사용은 허용하지만 그 oracle과 source map 자체를 독립 검토한다.

## 동일 조건 비교

남는 최소 후보에 동일 af 완료 계약·workload·CLI·권한·실패 조건·판정기를 적용한다. 전달·runtime·planner/병렬을 한꺼번에 바꾸지 않으며 맞출 수 없는 조건을 공개한다. contract_false_done·outcome_false_complete·false_block을 분리한다. 실패·재시도·검증·사람 개입을 비용에 포함하고 작은 실험으로 장기 TCO나 제품 전체 우위를 단정하지 않는다.

## 제출과 제한

명령·환경·입력·seed·사건 순서·원시 출력·기대 불변식·실제 결과를 제출하고 고장 변형으로 판정기를 확인한다. 검증한 capability에 한정해 진행·조건부 진행·보류, 최소 변경·운영 부담·잔여 위험·추천을 뒤집을 증거를 적는다. 문서 반영과 구현 검증 완료를 구분한다.

제품 구현·통합·배포·동결 변경은 하지 않는다. 검증용 최소 harness/model만 허용하며 환경·예산 부족으로 실행하지 못한 항목은 미검증으로 남긴다. 기존 Astra 결론은 가설이며 동의할 의무가 없다. 새로운 finding이 없으면 없다고 한다.

## 고정 증거와 출발 명령

- 실제 제품 SHA: `76653a015ca33abbc706f0d6d2e417d46ed17531`
- #74 비교 SHA: `2db5300ac565f9d5ceded549cbeb708ec8c3db86`
- 동결 제품 SHA: `4cb0eb9985d099eadcead62c6ab3f11fea13560c`
- 기존 작업 `2acf052`와 T4 미커밋 파일은 이번 실행 대상이 아니다.
- [REPRODUCE](REPRODUCE.md)에 따라 fresh fixture와 보존한 Temporal history를 검사한다.
- Astra 기준 실제 20fixture·continue35·kill4·replay20은 Fable 재실행 전 집계다. Fable 실행을 별도 기록한다.
- 모델29순차+4interleaving은 exhaustive proof가 아니다. existing continue_receipt와 proposed durable command/action receipt를 구분한다.
- 결과는 severity·재현 조건·고정 SHA 코드 위치·raw 근거·최소 변경·Astra와의 의견 차이를 포함한 한국어 보고서로 제출한다.
