---
name: tool-spec-draft
description: 공개 HTTPS 전용 선언형 HTTP 도구 명세 초안을 작성하고 소유자 승인 전 비활성(inert) 상태로 유지합니다.
triggers:
  - tool-spec
  - http-tool
  - schema
  - patch
---

# HTTP 도구 명세 초안 스킬

제안할 도구 ID, 대상 공개 HTTPS 출처, 최소 권한 등급을 맨 위에 요약하고, 선언형 `ProposedHttpToolSpecV1` 초안만 작성합니다.

## 작업 절차

1. 연동 대상 API의 공개 HTTPS 출처(`https://` bare origin), HTTP 메서드, 경로 템플릿(`..`·쿼리 인젝션 차단)을 검증합니다.
2. 입력·출력 JSON 스키마를 엄격하게 정의하고, 인증이 필요하면 평문 키 대신 `credentialSlot` 참조만 지정합니다.
3. 최소 권한 등급(`read_remote` 또는 `write_external`)과 실패 시 안전 동작을 명시하고, `inertUntilOwnerSignoff: true`를 유지합니다.
4. `verifiedScope`(검증한 스키마 필드·출처 규칙·매니페스트 `sha`)와 `unverifiedScope`(실제 원격 API 호출·자격 증명 연동·프로덕션 응답 편차)를 분리해 기록합니다.

## 안전·위임 규칙

- 사설 IP, 루프백, `.local`, 내부망 주소, 임의 셸 스크립트나 실행 코드는 도구 명세에 절대 포함하지 않습니다.
- 평문 API 키, 토큰, 시크릿을 명세나 예시 본문에 적지 않습니다.
- 생성된 `skill_patch` 산출물은 소유자 검토·승인(`signoff`) 전까지 100% 비활성 데이터로만 유지합니다.
