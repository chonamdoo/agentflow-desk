# iOS #1633 활성 연결 대조

- 앱은 `4d50ac3fe339c3c82d42d6ed9cf16894eae1cca9`에서 추출했다. 시험용 복사본에만 XCUITest를 추가했다. 기존 작업 폴더와 제품 코드는 변경하지 않았다.
- 전용 iPhone 14 시뮬레이터를 iOS 27.0, 390×844pt, 배율 3으로 실행했다. 격리한 Rust 서버에 페어링했다. 사용자의 기기, 실제 계정, 인증 자료, 모델과 외부 서비스는 사용하지 않았다.
- 앱 캡처는 `app`, 390×844pt 시안은 `reference`, 반투명 겹침은 `overlay`, RGB 절대 차이는 `difference`에 있다. `manifest.json`은 SHA-256과 차이가 있는 픽셀 수를 기록한다. 배경, 운영체제 영역, 내용 차이도 포함한다. 이 값으로 시각 승인을 판정하지 않았다.
- 시안은 `design/ui/agentflow/index.html`(SHA-256 `2590f41580da4ec5e935aaa411b4be779ecd79d62ad51df7754208550f5f2f16`)의 `base-usedApps`, `base-connManage`, `base-connOff`다. 원격 요청을 차단한 브라우저에서 각 테마를 그렸다.

## 검증 범위

1. 로컬 호스트가 내장 도구 `af-desk-server qa-mcp`를 `/api/mcp-marketplace/install`로 등록했다. `POST /api/mcp-marketplace/installs/qa-local/test` 전에는 `lastTestOk`가 없었고 검사 후 `true`였다. 도구 등록과 연결 검사까지만 실행했다. 모델을 통한 도구 실행은 시험하지 않았다.
2. 로컬 호스트가 `POST /api/connectors`로 Gmail에 `connected`, Slack에 `error`를 지정했다. 합성 상태를 앱이 읽는 시험이다. 공급자의 실제 로그인, 토큰 발급, 인증 성공이나 발송을 뜻하지 않는다.
3. 호스트가 합성 계정 `qa-mail`만 `DELETE /api/connectors/qa-mail`로 제거했다. 제거 전에 GET으로 Gmail과 Slack을 확인했고 제거 후에는 Slack만 남았다. 이 경로는 Rust의 로컬 소유자 권한을 사용한다. 앱이 계정을 삭제한 것으로 판정하지 않는다.

## 실앱과 시안의 차이

| 화면 | 원본 | #1633 |
|---|---|---|
| 사용 중 | 가로 360, 높이 104.44인 카드 2개. 첫 카드 상단 391.69, 둘째 506.13 | 시트 안 제목과 필터가 더 많은 세로 공간을 쓴다. 카드 안에 설명과 관리 버튼이 없고 전체 행이 상세로 연결된다. |
| 연결 관리 | 가로 366, 높이 548.09인 별도 대화상자 | Gmail 전체 상세에서 연결 방식, 연결된 봇 수, 로그인·권한, 해제 안내를 읽는다. |
| 연결 해제 | 가로 366, 높이 321.06인 확인 대화상자 | 해제 확인 대화상자와 해제 버튼이 없다. `connManage`의 하단 안내가 전부다. 따라서 `disconnect`는 시안만 제공한다. |
| 로컬 QA MCP | 목록은 GitHub 도구 예시다. | 격리 서버에서 연결 검사를 거친 실제 도구의 검사 결과와 버전을 본다. |

`mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ConnectionDirectory.swift`에서 사용 중 필터는 118행, 연결 상태는 229~246행, 상세는 451~468행이다. 서버의 `routes_batch3/channels_connectors.rs` 1423~1455행은 연결 삭제에 로컬 소유자 권한을 요구한다.

#1698의 `f211ad1f5c44fb4197bcb4a4c0a25f26b5011678`은 별도 후속 범위다. `ChannelPreview.swift` 199~204행과 212~232행은 실제 계정 상태와 예시 해제 동작을 구분한다. 이번 실앱은 #1633만 실행했다. #1698의 예시 해제 화면을 #1633의 실제 해제로 세지 않는다.

#1042 시각 일치 및 #868 전체 수락은 미충족이다. 실제 공급자 로그인과 폐기, 메시지 전송·재시도, 이전 권한 제거, 실구독 3종 호출, 오프라인·작은 높이·접근성 전체 시험은 이번 대상에서 제외했다.

## 실행 결과

두 테마에서 모두 사용 중인 연결에는 정상 Gmail(합성)과 검사 통과한 Local QA가 표시됐다. 오류 상태 Slack은 나타나지 않았다. Gmail 상세와 해제 안내 및 Local QA 검사 통과 표시를 확인했다. 호스트가 합성 Gmail을 삭제한 뒤 새로 고침하면 활성 목록에는 Local QA만 남는다. 연결 관리에는 Slack과 Local QA가 보였다.

- `WorkspaceRealServerUITests/testActiveAccounts` 라이트 34.096초, 다크 33.753초, 각 1회 실패 0건. 최초 수집에서 시뮬레이터의 링크 열기 확인과 SwiftUI 값 선택자를 수정한 뒤 최종 재실행했다.
- 두 테마 실측에서 카드 두 개의 x는 16pt, y는 각각 531.33pt와 595.33pt였다. 각 가로는 358pt, 높이는 52pt였다. 해제 안내 영역은 (16, 661.67), 358×94.33pt였다.
- 캡처 10장, 기준 6장이다. 시뮬레이터와 서버를 종료하고 전용 기기와 임시 서버 자료를 제거했다.
