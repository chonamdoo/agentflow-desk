# 앱과 시안의 공통 UI 기준

[디자인 시스템 원칙](../../adr/0008-design-system-ssot-and-shared-components.md)에 따라 앱, 와이어프레임, 디자인 시안은 같은 원본을 사용합니다.

| 변경할 항목 | 원본 |
| --- | --- |
| 밝은 테마와 어두운 테마의 색상 | [colors.json](../../../design/tokens/colors.json) |
| 글자, 아이콘, 컨트롤, 모서리, 선, 모션 | [primitives.json](../../../design/tokens/primitives.json) |
| 여백과 간격 | [spacing.json](../../../design/tokens/spacing.json) |

같은 역할에 같은 토큰 이름을 씁니다. 터치 영역 등 플랫폼별 차이도 원본에서 정합니다. 글자 크기에 여백 토큰을 쓰지 않습니다.

갤러리는 확정 시안의 색을 유지합니다. 미리보기에서 웹 색상을 쓰는 항목은 `preview.json`의 `mobilePreviewWebColors`에 명시합니다. 앱별 실제 색상은 `colors.json`의 각 플랫폼 값과 생성기 검사를 기준으로 확인합니다.

## 구현 순서

1. 기존 공통 컴포넌트를 먼저 확인합니다. Web은 [ui](../../../app/apps/web/src/components/ui), Mac은 [ui_components](../../../experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs), Android는 [components](../../../mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/components), iOS는 [AgentFlowDesignSystem](../../../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem)을 사용합니다.
2. 새로 만들거나 크게 바꾸는 화면은 [Nara 시안](../nara/README.md)을 따릅니다. [지금 앱의 시안](../../../design/ui/agentflow/index.html)은 앱과 같은 토큰을 사용하며, 화면에 Nara 시안을 적용할 때까지 기준입니다. 프로젝트 목록은 `mountAgentSidebar`, 입력창은 `mountFinalComposer`, 후보는 `mountComposerCandidates`에서 수정합니다. [시안 전용 효과와 별칭](../../../design/tokens/preview.json)은 제품 토큰과 분리합니다.
3. 토큰을 변경하면 저장소 루트에서 아래 명령으로 앱과 시안을 함께 갱신합니다. 생성된 파일은 직접 수정하지 않습니다.

```sh
cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- gen-spacing-tokens --repo-root . --write
cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- gen-design-tokens --repo-root . --write
node docs/design/agentflow-1215/generate-tokens.mjs
```

## 검증

- 앱 생성기의 두 명령에서 `--write`를 `--check`로 바꿔 실행합니다.
- `node docs/design/agentflow-1215/generate-tokens.mjs --check`로 생성 결과와 공통 파일 연결을 확인합니다. 세 검사는 `tools/check-adr-ci.sh`의 Stage 10에도 포함됩니다.
- 웹 의존성과 Playwright Chromium 설치 후 `node docs/design/agentflow-1215/check-rail.mjs`로 프로젝트 추가, 긴 이름, 선택 표시, 버튼 겹침을 확인합니다.
- `node docs/design/agentflow-1215/check-candidates.mjs`로 화면별 후보, 삽입, 취소와 포커스 이동을 확인합니다.
- `node docs/design/agentflow-1215/check-model-picker.mjs`로 모델 선택 버튼의 테두리 안쪽과 화살표 사이를 측정합니다.
- 선택된 프로젝트는 배경으로 구분합니다. 키보드 포커스는 표시합니다. 실제 앱의 동작은 [리뷰 기준](../../../REVIEW.md)에 따라 별도로 검증합니다.
- `node docs/design/agentflow-1215/check-preview-colors.mjs`로 업데이트 6개 상태를 네 플랫폼의 양쪽 테마에서 확인합니다. 시안 폴더를 내려받으면 오프라인에서도 열 수 있습니다.
- `node docs/design/agentflow-1215/check-gallery.mjs`로 갤러리와 홈 D안의 실제 연결, 테마, 입력 후보를 확인합니다.
- `node docs/design/agentflow-1215/check-popup-close.mjs`로 승인과 삭제 팝업을 `Escape`와 바깥 누르기로 닫는 규칙, 로컬 모델 스위치, 말로 적은 일정을 확인합니다.
- `node docs/design/agentflow-1215/check-screen-states.mjs`로 단계별 모델의 로그인과 파일 수정 가능 여부, 실행 위치의 도구 목록, 배운 점 고치기와 빼기, 봇 목표, 올리지 않기, 판정 저장, 계정 화면의 처음 보는 도구와 로그인 없는 도구를 네 기기에서 확인합니다.
- `node docs/design/agentflow-1215/check-wireframe-theme.mjs`로 화면 유형별 테마 전환과 로고를 확인합니다.
- [홈 D안](../../../design/ui/agentflow/index.html?device=Mac&theme=light#d-start)을 직접 열 수 있습니다. `?embed&device=Web&theme=dark&screen=d-start`는 갤러리 바깥에 넣는 미리보기 주소입니다. `node docs/design/agentflow-1215/check-final-composer.mjs`로 입력창과 좁은 화면의 사용량 메뉴를 확인합니다.
- `node docs/design/agentflow-1215/check-subscription-navigation.mjs`로 서비스별 구독과 좁은 사이드바의 더보기, 리포트 연결, 휴대폰 메뉴를 닫은 뒤 초안 복구를 확인합니다.
- `node docs/design/agentflow-1215/check-skill-evaluation.mjs`로 권한 · 프로젝트의 스킬 자동 평가 시안을 확인합니다. 구독 호출 없이 프로젝트별 설정, 한도, 실측 계획 승인과 취소, 예시 결과, 복원을 확인합니다. `AF_PREVIEW_OUTPUT`에 기존 폴더를 지정하면 네 화면의 밝은 테마와 어두운 테마를 캡처합니다.

### 갤러리 전체 화면 검사

저장소 루트에서 `node docs/design/agentflow-1215/check-all-views.mjs`를 실행합니다. 오프라인 Chromium에서 갤러리를 열고, 초기화 후 메뉴에 등록된 화면 ID와 정적 목록을 대조합니다. 각 기기가 지원하는 화면을 라이트와 다크로 한 번씩 확인합니다.

| 구분 | 화면 ID 수 | 기기·테마 조합 수 |
| --- | ---: | ---: |
| 정적 시안 | 357 | 2,184 |
| 첫 설정과 오류 복구 | 12 | 78 |
| 프로젝트 대화·그룹 대화·전송 결과 확인 | 3 | 24 |
| 합계 | 372 | 2,286 |

기기, 화면 ID, 테마, 표시 내용, 배경색, 글자색, 포커스 색, 화면 크기와 가로 넘침을 검사합니다. 첫 설정은 `#af-first-run`의 Shadow DOM에서 단계별 요소가 보이는지 확인합니다. 설치·로그인·로그인 실패는 Mac 전용입니다. 다른 기기에서 Mac으로 전환되는 경우는 합계에 넣지 않습니다.

화면을 추가하거나 지원 기기를 바꾸면 해당 화면의 검사 조건과 표의 수치를 함께 갱신합니다. 이 검사는 시안을 대상으로 합니다. 실제 제품은 플랫폼별 빌드에서 따로 확인합니다.

## 모바일 화면 깊이와 탭

[탭 표시 정책](../../../design/tokens/mobile-navigation.json)에서 하단 탭을 표시할 화면을 정합니다. [모바일 크기](../../../design/tokens/mobile-shell.json)에서 기기별 너비와 목록 폭을 정합니다. 생성기는 Kotlin과 Swift의 `AgentFlowMobileDepth`, 휴대폰 시안의 `afMobileNavigation`을 함께 갱신합니다.

| 화면 | 기준 | 돌아가는 방법 |
|---|---|---|
| 홈·확인·프로젝트 목록 | 휴대폰 3탭, 넓은 태블릿 4탭 | 같은 화면에서 필터를 바꿔도 탭 유지 |
| 봇 목록 | 태블릿에서 네 번째 탭을 표시할 때만 탭 유지 | 휴대폰에서는 열었던 화면으로 복귀 |
| 프로젝트 상세 | 목록과 상세가 나란히 보일 때만 탭 유지 | 한 열이면 목록과 검색어 복원 |
| 일정·설정·새 작업·대화 상세·Diff · PR | 하단 탭을 가리고 한 화면씩 이동 | 이전 화면으로 한 단계 복귀 |
| 입력 도구·선택 창 | 아래 화면을 남기고 배경 조작 차단 | 닫으면 원래 입력창과 초안으로 복귀 |

키보드가 올라오면 화면을 가리는 하단 탭을 숨깁니다. 화면이 넓어져도 사용자가 열어 둔 상세를 유지합니다. 닫기와 뒤로 가기는 같은 위치에 중복 배치하지 않습니다.

`node docs/design/agentflow-1215/generate-tokens.mjs --check`로 생성물 차이를 확인합니다. `node docs/design/agentflow-1215/check-mobile-navigation.mjs`로 두 테마의 휴대폰 시안에서 탭과 복귀 동작을 확인합니다. 네이티브 앱의 분할 화면은 플랫폼별로 따로 검증합니다.
