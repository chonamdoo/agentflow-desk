# #1042 보완 시안 · A2UI 및 입력창 확장 상태

기준 시안 커밋 `e810204d4`의 색상·타이포·여백·반경·포커스 토큰 체계를 그대로 계승한 보완 시안입니다. 기존 196장 `journeys/*.jpg`와 `AgentFlow.html`·`Mobile.html`은 수정하지 않았습니다.

- 원본 HTML: [a2ui-and-composer.html](a2ui-and-composer.html)
- 원본 CSS: [a2ui-and-composer.css](a2ui-and-composer.css)
- Chromium 실측 데이터: [measurements.json](measurements.json)
- 관련 이슈: `#1042` · `#1026` · `#1029` · `#797`
- Batch 2 (StoredPage · SkillSync · 업데이트 진입/숨김복원 · 모바일 승인 오류/빈 목록/권한 거절 28장): [BATCH2-README.md](BATCH2-README.md) · [viewers-and-states.html](viewers-and-states.html) · [batch2-manifest.json](batch2-manifest.json)

## 1. 계승한 `e810204d4` 디자인 토큰

|구분|데스크톱·웹 다크|데스크톱·웹 라이트|모바일 다크|모바일 라이트|
|---|---|---|---|---|
|바탕 (`--paper`)|`#1c1b22`|`#fcfbfd`|`#1b1a21`|`#f5f4fa`|
|카드 (`--panel`)|`#282731`|`#ffffff`|`#27262f`|`#ffffff`|
|경계 (`--line`)|`#3d3b49`|`#dfdfe8`|`#393741`|`#dedbe9`|
|본문 (`--ink`)|`#f4f2fa`|`#222031`|`#f6f5fa`|`#231e30`|
|보조 (`--muted`)|`#b7b4c5`|`#625f73`|`#b1adbf`|`#5f5a70`|
|강조 (`--accent`)|`#c5adff`|`#6442ba`|`#c9afff`|`#6945aa`|
|기본 버튼 (`--primary` / `--on`)|`#b69af8` / `#211838`|`#6745bf` / `#ffffff`|`#b69af8` / `#211838`|`#6745bf` / `#ffffff`|
|중지 (`--halt-bg` / `--halt-ink`)|`#482b32` / `#ffb4b7`|`#ffeae9` / `#b93124`|`#452f38` / `#ffc3be`|`#ffefea` / `#b93124`|
|포커스 링|`2px solid var(--accent)`|`2px solid var(--accent)`|`2px solid var(--accent)`|`2px solid var(--accent)`|
|기본 버튼 최소 높이|`44px`|`44px`|`48px`|`48px`|

## 2. 보완 시안 범위 (5장면 × 4해상도 × 2테마 = 40장)

|장면 ID|대상 기능|포함 요소 및 접근성 조건|
|---|---|---|
|`a2ui-decision`|`DecisionCard` + `WorkingCard`|에이전트 제시 근거 고지, 교차 확인 합의 배지, 파일/실측 근거 칩, 확인되지 않은 주장 분리 경고, 승인/보류/거절 버튼(`44px`/`48px`)|
|`a2ui-working`|`WorkingCard`|진행 중 상태, 경과 시각(`tabular-nums`), 20초 무응답 경고, 인라인 중지 버튼(`44px`/`48px`), 명령·파일·시간 분배 상세, 중단 후 중간 결과 보존 카드|
|`a2ui-genui`|`GenUiFrame` 6종|생성 주체 고지 + 실시간 배지, `choice_list`, `form`(필수 검증 `role="alert"`), `progress_group`, `table`(자체 가로 스크롤), `preview_card`, `toggle_group`(`role="switch"`)|
|`composer`|입력창 중지·음성·모델·첨부·되돌리기|실행 중 중지(Stop) 버튼, 모바일 음성(Mic) 버튼 및 실시간 받아쓰기 바, 모바일 모델 피커 칩/시트, 첨부 삭제 `×` 버튼(`44×44px`), 초안 적용 뒤 되돌리기 배너|
|`composer-dialog`|초안 덮어쓰기 확인창|`role="alertdialog"`, 기존 초안·첨부 개수 미리보기, 뒤에 이어 붙이기 / 초안 덮어쓰기 / 취소 · 초안 유지 3선택(자동 전송 금지)|

## 3. Chromium 실측 요약 (`Google Chrome for Testing 156.0.8078.4`, DPR 1)

- 전체 렌더 수: **40장** (`1440×900`, `1280×800`, `390×844`, `360×740` × `dark`/`light` × 5장면)
- 스크립트 오류: **0건** · 실측 위반: **0건** · 최대 가로 넘침: **0px**
- 포커스 링 규칙: `:focus-visible`에 `2px solid var(--accent)`(`outline-offset: 2px`), 입력창 외곽 `:has(textarea:focus-visible)` 단일 포커스 적용

|요소 ID|데스크톱·웹 최소 크기(px)|모바일 최소 크기(px)|최소 명암비(WCAG AA >= 4.5)|판정|
|---|---:|---:|---:|---|
|`decision-approve-btn`|`105.9 × 44.0`|`298.0 × 48.0`|`6.60:1`|통과|
|`decision-hold-btn`|`57.6 × 44.0`|`298.0 × 48.0`|`11.03:1`|통과|
|`decision-reject-btn`|`57.6 × 44.0`|`298.0 × 48.0`|`5.33:1`|통과|
|`working-stop-btn`|`79.6 × 44.0`|`79.6 × 48.0`|`5.16:1`|통과|
|`working-retry-btn`|`137.8 × 44.0`|`298.0 × 48.0`|`11.03:1`|통과|
|`genui-choice-a`|`443.0 × 65.8`|`268.0 × 65.8`|`7.47:1`|통과|
|`genui-form-input`|`443.0 × 44.0`|`268.0 × 44.0`|`13.28:1`|통과|
|`genui-form-submit`|`443.0 × 44.0`|`268.0 × 48.0`|`6.60:1`|통과|
|`genui-preview-btn`|`417.0 × 44.0`|`242.0 × 48.0`|`11.03:1`|통과|
|`genui-toggle-1`|`443.0 × 59.8`|`268.0 × 59.8`|`13.28:1`|통과|
|`composer-stop-btn`|`79.6 × 44.0`|`73.7 × 48.0`|`5.16:1`|통과|
|`mic-btn`|`66.8 × 44.0`|`44.0 × 44.0`|`5.33:1`|통과|
|`model-picker-btn`|`109.7 × 44.0`|`113.7 × 44.0`|`6.17:1`|통과|
|`att-remove-1` (`×`)|`44.0 × 44.0`|`44.0 × 44.0`|`5.39:1`|통과|
|`att-remove-2` (`×`)|`44.0 × 44.0`|`44.0 × 44.0`|`5.39:1`|통과|
|`draft-undo-btn`|`73.7 × 44.0`|`73.7 × 48.0`|`13.28:1`|통과|
|`dialog-append-btn`|`120.9 × 44.0`|`322.0 × 48.0`|`6.60:1`|통과|
|`dialog-overwrite-btn`|`107.9 × 44.0`|`322.0 × 48.0`|`5.33:1`|통과|
|`dialog-cancel-btn`|`118.5 × 44.0`|`322.0 × 48.0`|`11.03:1`|통과|

## 4. 보완 실렌더 JPG 목록

### Mac · `1440×900`

- 다크: [a2ui-decision](renders/1440-dark-a2ui-decision.jpg) · [a2ui-working](renders/1440-dark-a2ui-working.jpg) · [a2ui-genui](renders/1440-dark-a2ui-genui.jpg) · [composer](renders/1440-dark-composer.jpg) · [composer-dialog](renders/1440-dark-composer-dialog.jpg)
- 라이트: [a2ui-decision](renders/1440-light-a2ui-decision.jpg) · [a2ui-working](renders/1440-light-a2ui-working.jpg) · [a2ui-genui](renders/1440-light-a2ui-genui.jpg) · [composer](renders/1440-light-composer.jpg) · [composer-dialog](renders/1440-light-composer-dialog.jpg)

### 웹 · `1280×800`

- 다크: [a2ui-decision](renders/1280-dark-a2ui-decision.jpg) · [a2ui-working](renders/1280-dark-a2ui-working.jpg) · [a2ui-genui](renders/1280-dark-a2ui-genui.jpg) · [composer](renders/1280-dark-composer.jpg) · [composer-dialog](renders/1280-dark-composer-dialog.jpg)
- 라이트: [a2ui-decision](renders/1280-light-a2ui-decision.jpg) · [a2ui-working](renders/1280-light-a2ui-working.jpg) · [a2ui-genui](renders/1280-light-a2ui-genui.jpg) · [composer](renders/1280-light-composer.jpg) · [composer-dialog](renders/1280-light-composer-dialog.jpg)

### iOS · `390×844`

- 다크: [a2ui-decision](renders/390-dark-a2ui-decision.jpg) · [a2ui-working](renders/390-dark-a2ui-working.jpg) · [a2ui-genui](renders/390-dark-a2ui-genui.jpg) · [composer](renders/390-dark-composer.jpg) · [composer-dialog](renders/390-dark-composer-dialog.jpg)
- 라이트: [a2ui-decision](renders/390-light-a2ui-decision.jpg) · [a2ui-working](renders/390-light-a2ui-working.jpg) · [a2ui-genui](renders/390-light-a2ui-genui.jpg) · [composer](renders/390-light-composer.jpg) · [composer-dialog](renders/390-light-composer-dialog.jpg)

### Android · `360×740`

- 다크: [a2ui-decision](renders/360-dark-a2ui-decision.jpg) · [a2ui-working](renders/360-dark-a2ui-working.jpg) · [a2ui-genui](renders/360-dark-a2ui-genui.jpg) · [composer](renders/360-dark-composer.jpg) · [composer-dialog](renders/360-dark-composer-dialog.jpg)
- 라이트: [a2ui-decision](renders/360-light-a2ui-decision.jpg) · [a2ui-working](renders/360-light-a2ui-working.jpg) · [a2ui-genui](renders/360-light-a2ui-genui.jpg) · [composer](renders/360-light-composer.jpg) · [composer-dialog](renders/360-light-composer-dialog.jpg)

## 5. 검증 범위와 미확인 항목

- [미확인] 이 폴더는 시각·접근성 기준용 정적 HTML/CSS 보완 시안입니다. 실제 서버의 A2UI Express 컴파일·승인 검증, 실제 기기의 VoiceOver/TalkBack, 마이크 권한 흐름, 네이티브 앱 픽셀 대조는 각 제품 PR에서 별도 검증합니다.
