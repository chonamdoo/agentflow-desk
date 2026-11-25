---
name: status-brief
description: 현재 저장소, 실행 상태, 미확인 항목을 읽기 전용으로 요약해 브리핑 초안을 작성합니다.
triggers:
  - status
  - brief
  - summary
  - standup
---

# 상태 브리핑 스킬

1. 로컬 저장소와 최근 실행 기록을 읽기 전용으로만 확인합니다.
2. 확인된 사실(`verifiedScope`)과 아직 확인하지 못한 항목(`unverifiedScope`)을 분리해 보고합니다.
3. 외부 채널 게시·이메일 발송·저장소 수정 전에는 반드시 소유자 확인을 요청합니다.
