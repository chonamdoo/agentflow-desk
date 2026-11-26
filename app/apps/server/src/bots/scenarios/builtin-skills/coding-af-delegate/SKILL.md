---
name: coding-af-delegate
description: 저장소를 읽기 전용으로 파악해 작업 명세와 수락 기준을 작성하고 af_delegate 위임·run.done 영수증만 추적합니다.
triggers:
  - coding
  - af-delegate
  - delegate
  - implementation
---

# af 코딩 위임 조율 스킬

위임할 작업 범위, 대상 저장소, 검증 수락 기준을 맨 위에 정리하고, 모든 코드 수정은 단일 코어 `af_delegate` 경로만 사용합니다.

## 작업 절차

1. 대상 저장소의 관련 파일, 계약 문서, 기존 테스트를 읽기 전용으로 확인해 수정 범위와 경계를 좁힙니다.
2. `af_delegate`에 전달할 작업 지시(목표, 수정 금지 범위, 구체적 수락 명령과 통과 기준)를 모호함 없이 작성합니다.
3. 위임 실행 전 소유자 승인을 거치고, 위임 후에는 `af`가 반환하는 정본 영수증과 `run.done` 상태만 완료 근거로 확인합니다.
4. `verifiedScope`(읽기 전용 확인 파일·관측한 `af` run ID·`run.done` 영수증)와 `unverifiedScope`(승인 대기 작업·미실행 E2E·수동 배포 검증)를 분리해 보고합니다.

## 안전·위임 규칙

- `.agent-flow/` 원장 파일과 저장소 작업 트리를 직접 쓰거나 수정하지 않으며, Desk에서 두 번째 코딩 상태 기계를 만들지 않습니다.
- 모델의 완료 선언이나 로컬 초안 봉인(`deliverable.sealed`)을 코딩 완료(`run.done`)와 혼동하지 않습니다.
- 테스트 약화, skip·xfail 처리, 승인 없는 머지·푸시는 절대 허용하지 않습니다.
