---
name: control-desk
description: "desk-doctor 사전 진단과 User-POV Feature Map을 기준으로 AgentFlow Desk(GPUI·웹·iOS·Android)를 조작·검증하는 절차입니다."
license: MIT
metadata:
  version: "1.0.5"
  author: "agentflow-desk"
---

# AgentFlow Desk 사용자 관점 조작·검증 (`control-desk`)

AgentFlow Desk의 4개 클라이언트(GPUI 데스크톱, 웹, iOS, Android)를 실제 사용자 관점(User POV)에서 직접 조작하고 관찰 증거를 수집할 때 이 절차를 따릅니다. 배포된 스킬 번들 안의 요약 표는 `references/desk-feature-map.md`에 있고, 저장소 전체 원본은 `docs/qa/desk-feature-map.md`입니다.

## 1. 사전 진단 게이트 (`desk-doctor`)

어떤 화면이나 API를 조작하기 전에도 격리 대상 인스턴스를 먼저 준비하고 읽기 전용 진단 CLI로 운전 가능 여부를 확인합니다.

1. 상태를 바꾸는 검증(프로젝트 등록, 봇 실행, 룸 메시지, 설정 변경)은 먼저 격리된 `--worktree`(GPUI) 또는 전용 임시 `--home`과 별도 `--port`로 대상 인스턴스를 기동합니다. 소유자 승인 없이 사용자의 실운영 Desk 홈 디렉터리나 기본 포트를 변경하지 않습니다.
2. 기동한 대상 인스턴스의 파생 홈과 실제 포트를 지정해 `desk-doctor --json --home <derived_home> --port <effective_port>`를 실행합니다(이미 실행 중인 읽기 전용 점검 대상이라면 해당 인스턴스의 `--home`·`--port`를 명시합니다).
3. **`drivable == true`이고 종료 코드가 `0`일 때만** 다음 단계로 진행합니다.
4. `checks[id=server_health].detail.hostMode`가 `boot-hold`(또는 `quarantine`·`adopting`)이거나 `drivable == false`이면 즉시 중단하고 상태를 `BLOCKED`로 보고합니다. 원인을 추측하거나 `boot-hold`를 우회하지 않으며, `desk-doctor`가 출력한 실패 항목과 `remediation` 안내를 그대로 전달합니다.
5. 저장소 체크아웃 환경에서는 조작에 앞서 `cargo run --locked --quiet --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-feature-map-check -- --repo-root .`를 실행해 `docs/qa/desk-feature-map.md`에 기재된 셀렉터와 API 경로가 현재 코드와 어긋나지 않았는지 확인합니다.

## 2. 불변 판정 규칙과 경계

1. **관찰된 증거만 통과로 인정합니다.** 실행한 명령·API 호출, 종료 코드·HTTP 상태, 캡처된 화면·UI 계층·진단 로그가 모두 남아야 `PASS`입니다. 문장으로만 "동작 확인"이라 적거나 합성 통과(`PASS`)를 만들지 않습니다.
2. **환경·기기·권한 부재는 `BLOCKED`입니다.** GPUI 창 접근 권한, 브라우저 세션, Android 에뮬레이터, iOS 시뮬레이터, 또는 연결된 도구가 없으면 부족한 대상을 정확히 밝혀 `BLOCKED`로 보고합니다. 단위 테스트나 목(mock) 응답으로 실제 화면 검증을 대신하지 않습니다.
3. **시크릿 마스킹을 강제합니다.** 설치 토큰, 일회용 모바일 연결 코드, QR 원문, 세션 토큰, 쿠키, API 키, 비밀번호는 읽거나 채팅·명령 인자·로그·스크린샷·보고서에 평문으로 남기지 않습니다.
4. **자동 검증에서 유료 모델을 호출하지 않습니다.** 소유자의 명시적 승인이 없는 자동 실행에는 유료 LLM API를 쓰지 않습니다.
5. **제품 코드와 원장을 임의로 고치지 않습니다.** 검증을 통과시키려고 앱 코드·셀렉터·기준 화면을 수정하거나 `af` 원장 파일을 직접 편집하지 않습니다.
6. **완료와 승인 경계를 지킵니다.** `control-desk` 점검 결과는 관찰 증거일 뿐이며, **`af` `run.done`이나 머지 승인을 절대 대신하지 않습니다.**

## 3. 표면별 사용자 관점 조작 절차

모든 시나리오의 사전 조건, 검증된 셀렉터, 기대 상태는 `references/desk-feature-map.md`와 저장소의 `docs/qa/desk-feature-map.md`를 따릅니다.

### GPUI 데스크톱 (`desk-gpui`)
1. `desk-gpui`를 격리된 `--worktree`로 기동한 뒤 파생 홈·포트로 `desk-doctor --json --home <derived_home> --port <effective_port>` 통과를 확인합니다. 워크트리 격리 가드가 종료 코드 `2`로 거절하면 우회하지 않고 즉시 `BLOCKED`로 멈춥니다.
2. Feature Map에 등록된 `gpui-id:` 요소와 전역 단축키(`secondary-1`·`2`·`4`·`5`·`6`, `secondary-k`)로 핵심 여정(홈·프로젝트, 1:1 봇 대화, 그룹 룸·Stop & Send, 사람 승인·전체 정지, QA 화면, 설정·기기 연결, 시장 조사 봇·스킬)을 이동합니다.
3. 레이아웃·잘림·오버플로 점검은 스타일 추측을 금지하고 실제 렌더링 바운딩 박스를 실측합니다. 특히 한 줄 제목·배지 옆 텍스트가 세로로 찌그러지는 현상(`width < 28px && height > 44px`)이 없는지 확인합니다.

### 웹 클라이언트 (`app/apps/web`)
1. `api:/api/qa/browser/sessions` 또는 격리된 로컬 서버 브라우저 세션에서 Feature Map의 `testid:` 셀렉터로 요소를 조작합니다.
2. 데스크톱(`1440x900`, `1024x768`)과 모바일 뷰포트(`390x844`)에서 수평 오버플로(`scrollWidth <= innerWidth`)와 콘솔·페이지 오류(`console.error`, `pageerror`) 0건을 확인합니다.
3. 강제 클릭이나 DOM 값 직접 대입으로 가림·비활성 상태를 우회하지 않습니다.

### iOS (`mobile/ios`) 및 Android (`mobile/android`)
1. `xcrun simctl list devices booted`와 `adb devices`로 명시적 `deviceId`(UDID·시리얼)를 지정합니다. 첫 번째 기기를 암묵적으로 선택하지 않습니다.
2. Feature Map의 `ios-id:`(`accessibilityIdentifier`)와 `android-tag:`(`testTag`, 없는 화면은 Compose 의미 라벨·텍스트 계층) 및 `api:/api/qa/mobile/devices` 계열 경로를 기준으로 실제 화면 계층과 상태를 확인합니다.
3. 모바일 기기 연결 검증에서는 공개 `api:/api/health` 200 응답만으로 연결 완료를 판정하지 않습니다. 실제 Desk의 Tailscale HTTPS 주소에서 인증된 `api:/api/snapshot`으로 프로젝트 목록이 일치하는지 확인하며, 인증 실패(`401`·`403`)는 `FAIL`, 코드 발급·권한 차단으로 미실행이면 `BLOCKED`로 구분합니다. 에뮬레이터·시뮬레이터 결과를 실기기 검증으로 보고하지 않습니다.

## 4. 결과 보고 형식

모든 점검 보고에는 아래 5개 항목을 간결하게 적습니다.

1. **사전 진단(`desk-doctor`):** 대상 `--home`/`--port`, 실행 명령, 종료 코드, `drivable`, `checks[id=server_health].detail.hostMode`, 실패·경고 항목 요약.
2. **대상과 격리 환경:** 점검한 표면(GPUI·웹·iOS·Android), `--worktree` 또는 `--home` 격리 경로, 명시적 `deviceId`.
3. **여정별 판정과 실측 증거:** 핵심 여정별 `PASS` / `FAIL` / `BLOCKED` / `NOT_RUN`, 사용한 셀렉터·API 경로, 관찰된 화면·응답·오류 수(시크릿 마스킹 완료).
4. **결함과 환경 차단 분리:** 재현 가능한 제품 결함(최소 재현 절차 포함)과 환경·도구·권한 차단(`BLOCKED`)을 분리해 기록.
5. **완료 경계 명시:** 보고 끝에 이 결과가 관찰 증거이며 `af` `run.done`이나 머지 승인을 대신하지 않음을 명시합니다.
