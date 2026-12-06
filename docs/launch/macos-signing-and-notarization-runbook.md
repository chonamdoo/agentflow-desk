# macOS Developer ID 서명·공증 실행 가이드 (사람 전용)

AgentFlow Desk macOS 설치본(`AgentFlow.app`과 `.dmg`)을 Apple Developer ID로 서명하고 공증·스테이플링할 때 사람이 자신의 Mac에서 실행하는 절차입니다. 기준 명세는 `design/SPEC/M5.md` §3·§5(C26)·§7(M5-4, M5-5)과 `docs/qa/regression-scenarios.md` §6(RL-1~RL-3, RL-5)입니다.

## 1. 역할 분리와 보안 규칙

- **에이전트 범위**: 스크립트·권한(entitlements) 설정 작성과 `CODESIGN_IDENTITY=-` 임시 서명 자동 검증만 수행합니다. 인증서, 개인 키, `.p12` 파일, 공증 자격 증명, 사용자 로그인 키체인의 비밀 데이터를 받거나 읽거나 출력하지 않습니다.
- **사람 범위**: 실제 Developer ID 서명과 Apple 공증(`xcrun notarytool`)은 반드시 사람이 자신의 Mac 터미널에서 직접 실행합니다.
- **키체인 전용(`CSC_NAME`)**: 서명 신원은 macOS 키체인의 `CSC_NAME`만 사용합니다. `.p12`/`.pfx` 파일과 관련 환경 변수(`CSC_LINK`, `CSC_KEY_PASSWORD`, `APPLE_CERT_P12`, `P12_PASSWORD`, `MAC_CERTS` 등)는 스크립트가 즉시 거부합니다.
- **자격 증명 인자 금지**: 공증 자격 증명은 `xcrun notarytool store-credentials`로 키체인 프로필에 미리 저장하고, 스크립트에는 `--keychain-profile <프로필 이름>`만 전달합니다. `--password`, `--apple-id`, `--team-id`, `--key` 같은 인자는 거부하며, 로그에 남을 수 있는 민감 값과 프로필 이름은 `[REDACTED]`로 가립니다.

## 2. 권한(Entitlements) 구성

Hardened Runtime(`--options runtime`) 서명 시 아래 두 파일만 사용합니다. 비임시 서명에서 파일이 없거나 금지된 키가 포함되면 스크립트가 실패합니다.

| 대상 | 파일 경로 | 포함 키 | 근거 |
|---|---|---|---|
| `AgentFlow.app` | `experiments/desk-gpui/signing/AgentFlow.entitlements` | `com.apple.security.automation.apple-events` (`true`) | `AgentFlow.app/Contents/Info.plist`의 `NSAppleEventsUsageDescription`에 대응 |
| `AgentFlowComputerUse.app` | `experiments/desk-gpui/signing/AgentFlowComputerUse.entitlements` | 없음 (빈 `<dict/>`) | 손쉬운 사용·화면 기록은 TCC로 제어하며 추가 권한을 상속하지 않음 |
| `Contents/Resources/bin/*` | 별도 앱 권한 미부여 | Hardened Runtime과 보안 타임스탬프만 적용 | CLI·서버 바이너리 최소 권한 원칙 |

다음 공증 차단·고위험 키는 검증 스크립트가 자동으로 거부합니다.

- `com.apple.security.get-task-allow`
- `com.apple.security.cs.disable-library-validation`
- `com.apple.security.cs.allow-unsigned-executable-memory`
- `com.apple.security.cs.allow-dyld-environment-variables`
- `com.apple.security.cs.allow-jit`

## 3. 사전 준비 (최초 1회, 사람 Mac 전용)

### 3.1 키체인의 Developer ID 인증서 이름 확인

로그인 키체인에 유효한 `Developer ID Application` 인증서가 설치되어 있는지 확인합니다.

```sh
security find-identity -v -p codesigning
```

출력에서 `"Developer ID Application: <이름> (<팀 ID>)"` 문자열을 확인합니다. 같은 이름의 갱신 인증서가 2개 이상이면 서명 시 `CODESIGN_IDENTITY=<40자리 SHA-1 해시>`로 대상을 지정합니다.

### 3.2 `notarytool` 키체인 프로필 저장

Apple ID와 앱 전용 암호는 대화형 프롬프트로 입력해 macOS 키체인 프로필에 저장합니다.

```sh
xcrun notarytool store-credentials "agentflow-notary" \
  --apple-id "<APPLE_ID>" \
  --team-id "<TEAM_ID>"
```

실행 시 앱 전용 암호 입력 프롬프트가 뜨면 값을 입력합니다. 암호를 명령줄 인자로 넘기지 않습니다.

## 4. 서명·공증·패키징 절차 (RL-1 → RL-2)

저장소 루트에서 순서대로 실행합니다.

### 4.1 서명 신원 환경 변수 설정

```sh
unset CODESIGN_IDENTITY
export CSC_NAME="Developer ID Application: <이름> (<팀 ID>)"
export SIGN_REQUIRE_DEVELOPER_ID=1
```

이전에 `.p12` 관련 환경 변수를 썼다면 미리 해제합니다.

```sh
unset CSC_LINK CSC_KEY_PASSWORD APPLE_CERT_P12 APPLE_CERTIFICATE_P12 CODESIGN_P12 SIGNING_P12 SIGNING_CERT_P12 P12_PATH P12_PASSWORD MAC_CERTS
```

### 4.2 앱 빌드 및 Developer ID 서명

`bundle-macos-app.sh`가 바이너리와 `AgentFlowComputerUse.app`을 묶은 뒤 `sign-macos-app.sh`로 안쪽부터 서명하고 `check-mac-signature.sh --mode developer-id`로 모든 Mach-O 바이너리를 검증합니다.

```sh
sh experiments/desk-gpui/scripts/bundle-macos-app.sh
```

이미 생성된 `.app`만 다시 서명하려면 다음 명령을 사용합니다.

```sh
sh experiments/desk-gpui/scripts/sign-macos-app.sh \
  --app experiments/desk-gpui/dist/AgentFlow.app \
  --require-developer-id
```

### 4.3 `.app` 서명 및 Mach-O 전수 점검

```sh
sh experiments/desk-gpui/scripts/check-mac-signature.sh \
  --mode developer-id \
  experiments/desk-gpui/dist/AgentFlow.app
```

합격 기준: `PASS: verified <N> Mach-O binaries in ... (mode=developer-id)`가 출력되고 종료 코드가 `0`입니다.

### 4.4 공증·DMG 패키징 사전 점검 (선택)

실제 Apple 서버에 제출하기 전에 입력과 실행 계획을 확인합니다.

```sh
sh experiments/desk-gpui/scripts/release-mac.sh \
  --app experiments/desk-gpui/dist/AgentFlow.app \
  --keychain-profile "agentflow-notary" \
  --dry-run
```

### 4.5 RL-1(`.app` 공증·스테이플링) + RL-2(`.dmg` 생성·서명·공증·이중 스테이플링)

아래 명령 하나가 RL-1(`.app` 압축 제출 → 공증 대기 → `.app` 스테이플링·검증 → `spctl` 검사)을 먼저 마친 뒤, 스테이플링된 `.app`으로 `.dmg`를 만들고 RL-2(`.dmg` 서명 → 제출 → 스테이플링·검증 → `.sha256` 생성)까지 실행합니다.

```sh
sh experiments/desk-gpui/scripts/release-mac.sh \
  --app experiments/desk-gpui/dist/AgentFlow.app \
  --keychain-profile "agentflow-notary"
```

출력 경로를 직접 지정하려면 `--dmg <경로/AgentFlow-<버전>-apple-silicon.dmg>`를 추가합니다.

합격 기준: `RELEASE PASS: notarized and stapled ...`가 출력되고 `.dmg`와 `.dmg.sha256` 파일이 생성됩니다.

## 5. 사후 검증 (M5-4, RL-3, S31)

### 5.1 M5-4 필수 4개 검증 명령

```sh
APP="experiments/desk-gpui/dist/AgentFlow.app"
DMG="experiments/desk-gpui/dist/AgentFlow-<버전>-apple-silicon.dmg"

codesign --verify --deep --strict --verbose=2 "$APP"
spctl --assess --type execute --verbose=4 "$APP"
xcrun stapler validate "$APP"
xcrun stapler validate "$DMG"
```

`<버전>`은 `AgentFlow.app/Contents/Info.plist`의 `CFBundleShortVersionString` 값(현재 `0.7.14`)으로 바꿉니다.

기대 결과:

- `codesign`: `valid on disk` 및 `satisfies its Designated Requirement`
- `spctl`: `accepted` 및 `source=Notarized Developer ID`
- `stapler validate`: `.app`과 `.dmg` 모두 `The validate action worked!`

### 5.2 첫 실행으로 복사한 `af` 서명 유지 확인

번들에 `af`가 포함되어 첫 실행에서 `<state>/install/<version>/af`로 복사된 경우 서명이 그대로 유지되는지 확인합니다.

```sh
codesign --verify --strict "<state>/install/<version>/af"
sh experiments/desk-gpui/scripts/check-mac-signature.sh \
  --mode notarized \
  --copied-af "<state>/install/<version>/af" \
  "$APP"
```

### 5.3 S31 (`af` Hardened Runtime 동작 확인)

Hardened Runtime이 켜진 `af`가 macOS에서 Seatbelt 격리와 프로세스 조회를 정상 수행하는지 확인합니다(`M5.md` §4 S31). 추가 권한이 필요한 오류가 나오면 목록을 기록해 결정 문서로 공유합니다.

> `[미확인]` 실제 번들 `af` 바이너리에 Hardened Runtime(`--options runtime`)을 적용한 뒤 macOS에서 `af doctor`와 격리 `verify` 실행이 추가 권한 없이 통과하는지는 사람이 서명된 `.app`에서 직접 확인해야 합니다.

```sh
codesign --verify --strict "$APP/Contents/Resources/bin/af"
"$APP/Contents/Resources/bin/af" doctor
```

등록된 임시 테스트 저장소에서 `af`의 격리 `verify` 경로(`verify` 실행 1회)까지 함께 수행해 Seatbelt·프로세스 조회 거부가 없는지 확인합니다.

### 5.4 RL-3 (SHA-256 대조 및 Finder·Dock 실행 확인)

```sh
(cd experiments/desk-gpui/dist && shasum -a 256 -c "$(basename "$DMG").sha256")
```

이후 DMG를 Finder에서 마운트해 `AgentFlow.app`을 `/Applications`로 복사하고 Dock에서 실행했을 때 Gatekeeper 경고 없이 열리는지 확인합니다.

## 6. 작업 후 정리 (RL-5)

```sh
unset CSC_NAME CODESIGN_IDENTITY SIGN_REQUIRE_DEVELOPER_ID
```

## 7. 자주 발생하는 오류와 조치

| 증상 | 원인 | 조치 |
|---|---|---|
| `CSC_LINK is forbidden` 등 `.p12` 오류 | 셸에 `.p12` 관련 환경 변수가 남아 있음 | `unset CSC_LINK CSC_KEY_PASSWORD ...`로 해제하고 `CSC_NAME`만 설정합니다. |
| `ad-hoc CODESIGN_IDENTITY=-` 거부 | `CODESIGN_IDENTITY=-`가 환경에 남아 있음 | `unset CODESIGN_IDENTITY` 후 `CSC_NAME`으로 다시 실행합니다. |
| `timestamp service is not available` | 오프라인이거나 Apple 타임스탬프 서버 연결 불가 | 네트워크 연결을 확인한 뒤 다시 실행합니다. `CSC_NAME` 모드에서는 공증 불가 빌드를 막기 위해 타임스탬프를 생략하지 않습니다. |
| `codesign`의 모호한 신원 오류(`ambiguous (matches ...)`, `CSC_NAME` 설정 시) 또는 자동 탐색 시 `2 valid Developer ID Application identities` | 갱신 등으로 같은 이름의 인증서가 키체인에 2개 이상 존재 | `security find-identity -v -p codesigning`에서 사용할 40자리 SHA-1 해시를 골라 `export CODESIGN_IDENTITY="<40자리 해시>"`로 지정합니다. |
| `Mach-O signature verification failed` | 번들 내부에 서명되지 않은 바이너리나 동적 라이브러리가 포함됨 | `sign-macos-app.sh`로 안쪽 바이너리부터 다시 서명하고 `check-mac-signature.sh`를 재실행합니다. |
