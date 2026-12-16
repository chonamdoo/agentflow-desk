# 앱과 시안의 공통 UI 기준

[디자인 시스템 원칙](../../adr/0008-design-system-ssot-and-shared-components.md)에 따라 앱, 와이어프레임, 디자인 시안은 같은 원본을 사용합니다.

| 변경할 항목 | 원본 |
| --- | --- |
| 밝은 테마와 어두운 테마의 색상 | [colors.json](../../../design/tokens/colors.json) |
| 글자, 아이콘, 컨트롤, 모서리, 선, 모션 | [primitives.json](../../../design/tokens/primitives.json) |
| 여백과 간격 | [spacing.json](../../../design/tokens/spacing.json) |

같은 역할에 같은 토큰 이름을 씁니다. 터치 영역 등 플랫폼별 차이도 원본에서 정합니다. 글자 크기에 여백 토큰을 쓰지 않습니다.

## 구현 순서

1. 기존 공통 컴포넌트를 먼저 확인합니다. Web은 [ui](../../../app/apps/web/src/components/ui), Mac은 [ui_components](../../../experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs), Android는 [components](../../../mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/components), iOS는 [AgentFlowDesignSystem](../../../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem)을 사용합니다.
2. 시안의 공통 스타일과 선택 화살표는 [theme.js](theme.js), 프로젝트 목록과 추가 버튼은 [project-rail.js](project-rail.js), @와 / 후보 목록은 [composer-candidates.js](composer-candidates.js)에서 수정합니다. 새 화면도 같은 파일을 불러옵니다. 기존 화면의 마크업과 수치를 복제하지 않습니다.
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
- `node docs/design/agentflow-1215/check-preview-colors.mjs`로 업데이트 6개 상태를 네 플랫폼의 양쪽 테마에서 확인합니다. HTML을 HTTP로 제공할 때는 저장소 루트를 기준으로 `design/ui/agentflow/`와 `docs/design/agentflow-1215/`를 함께 제공합니다. 두 경로를 유지하면 파일을 직접 열어도 공통 토큰을 읽습니다.
- `node docs/design/agentflow-1215/check-gallery.mjs`로 갤러리와 홈 D안의 실제 연결, 테마, 입력 후보를 확인합니다.
- `node docs/design/agentflow-1215/check-wireframe-theme.mjs`로 화면 유형별 테마 전환과 로고를 확인합니다.
- 홈 D안은 `design/ui/agentflow/supplements/project-home/`에서 `node build.cjs`로 다시 만듭니다. 갤러리와 기기별 미리보기는 모두 `d-start`를 엽니다. 홈, 프로젝트, 봇, 그룹은 [공통 입력창](final-composer.js)을 사용합니다. `node docs/design/agentflow-1215/check-final-composer.mjs`로 폭과 제어 순서를 확인합니다. 과거 캡처는 변경 전 기록입니다.
- `node docs/design/agentflow-1215/check-all-views.mjs`로 전체 지원 조합의 본문과 배경, 테마, 가로 넘침, 갤러리의 화면 ID와 크기를 대조합니다.
