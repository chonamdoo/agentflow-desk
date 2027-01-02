# mobile/: Android · iOS 클라이언트 작업 안내

> 저장소 공통 불변식(`run.done`, `af` 단일 코어, 리뷰 최대 3라운드, `lint-diff`)은 루트 [`../AGENTS.md`](../AGENTS.md)를 먼저 따른다. 이 파일은 `mobile/android/`(Kotlin/Compose Gradle)와 `mobile/ios/`(`AgentFlowKit` Swift Package · `AgentFlow.xcodeproj`)를 다룰 때만 본다.

## 범위와 정본 `§` 포인터

- **원격 인증·모바일 QA 계약**: [`../design/SPEC/CONTRACTS.md`](../design/SPEC/CONTRACTS.md) `§7.6:703`(사설 tailnet 전용), `§27`(모바일 QA), `§28`(`capabilities`)
- **금지 규칙·중단 조건**: [`../design/SPEC/IMPLEMENTER-GUIDE.md`](../design/SPEC/IMPLEMENTER-GUIDE.md) `§3`, `§5`
- **디자인 SSOT·스킬 경계**: [`../docs/adr/0008-design-system-ssot-and-shared-components.md`](../docs/adr/0008-design-system-ssot-and-shared-components.md), [`../docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md`](../docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md)

## 수락 명령

| 플랫폼 | 명령 |
|---|---|
| Android 단위 시험 · 디버그 빌드 (`mobile/android/`) | `./gradlew testDebugUnitTest` · `./gradlew assembleDebug` |
| iOS 패키지 시험 (루트 기준) | `swift test --package-path mobile/ios/Packages/AgentFlowKit` |
| iOS 앱 시뮬레이터 빌드 (루트 기준) | `xcodebuild -project mobile/ios/AgentFlow.xcodeproj -scheme AgentFlow -destination 'generic/platform=iOS Simulator' CODE_SIGN_ALLOWED=NO build` |
| 커밋 전 diff 린트 (루트 기준) | `sh tools/lint-diff.sh --staged` |

## 지역 규칙

- 새 UI 부품을 만들기 전에 저장소 루트의 `design/tokens/shared-parts.json`을 확인하고 `docs/design/nara/template-slot.html`로 만든 시안을 먼저 승인받는다.
- 디자인 시안은 [Nara 작업 지침](../docs/design/nara/AGENTS.md)을 따른다.
- 비공개 키·서명 인증서·토큰 파일은 읽거나 옮기거나 커밋하지 않는다(루트 `AGENTS.md` §3).
- Android XML/Kotlin 및 Swift 테스트에서 `skip`·린트 억제(`@Suppress`, `@Ignore`)와 외부 경쟁 제품명 사용을 금지한다.
- 기기 없는 Android 단위·iOS 패키지 선별 검사는 루트 [`../README.md#local-dev-check`](../README.md#local-dev-check)에 따라 `python3 tools/dev-check.py --parallel --wait 60`으로 실행하고, 기기·공유 자원·전체 시험은 단독 실행한다.
