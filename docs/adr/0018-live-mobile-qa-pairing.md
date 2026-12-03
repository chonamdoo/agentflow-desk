---
status: accepted
date: 2026-12-02
scope: agentflow-desk (mobile/android, mobile/ios, desk-gpui, af-desk-server)
---

# ADR-0018: 모바일 연결 QA는 두 네이티브 앱에서 실제 Desk 프로젝트를 조회해야 통과한다

Android 에뮬레이터와 iPhone 시뮬레이터에서 각각 현재 소스를 빌드하고, 사용자가 지정한 Desk에 Tailscale HTTPS로 연결한다. 호스트 주소와 일회용 코드 입력도 QA에 포함한다. 사용자가 연결을 요청했다면 QA 담당 에이전트가 허용된 제품 화면에서 발급과 입력을 진행한다. 이미 승인된 세션이 같은 호스트에서 유효하면 다시 발급하지 않는다.

## 배경

공개 경로인 `GET /api/health`는 페어링 전에도 `200`을 반환한다. Android 설정에서 호스트가 ‘연결됨’으로 보여도 홈에서는 ‘재연결 필요’가 나올 수 있다. 따라서 빌드 성공, 주소 입력, 서버 도달, 앱 인증은 따로 판정한다. 단위 테스트나 다른 시뮬레이터의 로그인 상태로 대신하지 않는다.

2026-12-02에 `Medium_Phone`(Android 17)과 `iPhone 18 Pro`(iOS 27.0)에서 실제 Debug 빌드를 실행했다. 두 기기 모두 TLS 인증서 검증을 통과했고, `/api/health`는 `200`, 자격 증명 없이 호출한 `/api/snapshot`은 `401`이었다. Mac 설정에서 AgentDeck의 기기 제어는 켜져 있었지만 이 QA 프로세스가 Desk 창에 접근하자 macOS는 `-25211`을 반환했다. 두 결과가 다른 원인은 확인하지 못했다. 이 실행은 두 플랫폼 모두 코드 발급 전 `BLOCKED`이며, 인증된 프로젝트 조회는 미실행이다.

## 실행 절차

1. `adb devices`와 `xcrun simctl list devices booted`로 대상 기기를 고른다. Android에서는 `mobile/android`의 `:app:assembleDebug`로 만든 APK를 `adb -s "$SERIAL" install -r`로 설치하고 `com.agentflow.mobile/.MainActivity`를 연다. iPhone에서는 `mobile/ios/AgentFlow.xcodeproj`의 `AgentFlow` 스킴을 선택한 UDID로 Debug 빌드한 뒤 `xcrun simctl install`과 `xcrun simctl launch "$UDID" app.agentflow.ios`로 실행한다. 기존 앱 데이터는 지우지 않는다.
2. Mac의 `tailscale serve status`에 나온 HTTPS 주소를 요청한 Desk와 대조한다. 두 기기에서 그 주소의 `/api/health`를 인증서 검증을 켠 채 확인한다. 루프백, 다른 포트의 테스트 서버, 모의 응답으로 바꾸지 않는다.
3. 새 세션이 필요하면 Mac AgentFlow의 **설정 → 모바일 기기 연결 → 페어링 QR 발급**에서 첫 기기용 코드를 발급한다. 앱의 직접 입력 화면에 호스트 주소를 넣고, Desk의 **수동 교환 코드 복사**로 받은 일회용 코드를 연결 코드 칸에 붙여 넣는다. 데스크톱과 앱의 호스트·권한을 확인하고, 대조 코드가 표시되면 두 화면에서 일치할 때만 진행한다. 첫 기기의 교환이 끝난 다음 두 번째 기기에 새 코드를 발급한다. 만료되거나 사용한 코드를 재사용하지 않는다.
4. 각 앱에서 **프로젝트**를 열고 새로 조회한다. 인증된 `GET /api/snapshot` 결과와 등록된 프로젝트 목록이 일치해야 한다. 실제 Desk에 프로젝트가 없으면 성공 응답과 정상 빈 목록을 **둘 다** 확인한다. 캐시된 목록이나 오류 뒤의 빈 화면은 증거가 아니다.

## 권한과 판정

- 일회용 코드는 기기 하나를 등록하기 위한 값이다. 에이전트는 페어링 화면의 복사·붙여넣기나 QR 교환만 사용하고 코드, QR 원문, 세션 토큰을 읽어 채팅·명령 인자·로그·스크린샷·빌드 설정에 남기지 않는다. Debug 빌드에도 공용 토큰을 넣지 않는다. 로그인 파일·키체인·서버 설치 토큰에서 값을 꺼내는 것은 대안이 아니다.
- 데스크톱 조작 권한이나 소유자 확인이 필요하면 **그 단계만** 사람에게 요청한다. 접근 권한을 우회하거나 실제 Desk 대신 다른 서버에 붙여 통과시키지 않는다. 조회 QA 중 프로젝트를 만들거나 유료 모델을 호출하지 않는다.
- QA 결과에는 플랫폼별 기기·빌드, HTTPS 응답, 페어링 결과, 프로젝트 조회 결과를 따로 남긴다. **두 플랫폼 모두** 인증된 조회를 확인해야 `PASS`다. `401` 또는 `403`을 받은 조회는 실패다. 발급이나 승인에서 멈춰 조회를 실행하지 못했다면 `BLOCKED`와 원인을 남긴다. 에뮬레이터·시뮬레이터 결과를 물리 단말 검증으로 보고하지 않는다.

이 결정은 [ADR-0001의 실사용 계약 검증 원칙](0001-coding-and-design-principles.md)과 [구현자 안내의 비밀 취급 규칙](../../design/SPEC/IMPLEMENTER-GUIDE.md)을 모바일 연결 QA에 적용한다.
