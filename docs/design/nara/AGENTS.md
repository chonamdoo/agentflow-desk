# Nara 시안 작업

## 정본
- `template-slot.html`을 복사해 `body-slot` 본문만 바꾼다.
- `system/index.js`와 `design-system.html`에서 공용 부품을 찾는다.
- `PARTS.md`와 `design/tokens/shared-parts.json`을 대조하고 구현 전에 시안 승인을 받는다.

## 불변 조건
- 왼쪽은 로고, 고정한 대화, 봇 얼굴과 사용량·설정 푸터를 유지한다.
- 오른쪽은 스레드 자동화와 에이전트 목록·상세를 유지한다.
- 이전 턴은 중복 요청을 막고 입력창은 + 도구와 답장 대상을 유지한다.
- 행 구분선은 곧게, 고정 행 끝 여백은 8px 이상, 카드 안쪽은 12px 이상 둔다.
- 상태와 경고는 한 번만 표시하고 강조 동작은 하나만 둔다.

## 단일 프리뷰
- 최신 main을 포함한 작업본에서 `node tools/export-nara-preview.mjs`로 통합본 하나만 교체한다.

## 저장소 루트에서 확인
- `node docs/design/nara/check.mjs`
- `node docs/design/nara/check-feature-links.mjs all`
- `sh tools/lint-diff.sh --staged`
