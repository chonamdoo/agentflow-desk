# iOS 입력 도구 검증

대상은 PR #1714의 82ec10b2810734556e30963828efce6a60961b1a입니다. iOS 27의 iPhone 14 시뮬레이터에서 390×844pt로 확인했습니다.

- [시안과 실제 화면, 겹침 비교](tools.html), [행별 측정값](tools.csv), [XCTest 출력 발췌](tools-measurements.log)
- `python3 tools/dev-check.py --parallel ios --filter 'ComposerDirectoryQueryTests|AppUpdateAndComposerTests|HomeShellUiTests'`로 44개 시험을 통과했습니다.
- 실서버에 연결한 임시 XCTest `WorkspaceRealServerUITests/testQuickTools`는 라이트와 다크에서 각각 1회씩 통과했습니다.
- 7개 공통 항목의 위치와 크기는 두 테마에서 시안과 모두 0pt 차이입니다. 계정 항목은 스크롤한 뒤 터치할 수 있었습니다.
- 실행 권한을 확인했고, 서버에서 받은 스킬을 초안에 넣었습니다. 모델로 전송하지 않았습니다. 사진 선택은 앱에서 지원하는 실제 동작입니다.
- 최종 캡처 환경에는 등록한 봇이 없어 멘션에서 파일 추가만 보입니다. 이 커밋에서 봇 선택까지 확인하지는 못했습니다.
- `sh tools/lint-diff.sh --staged`와 변경분 공백 검사에 통과했습니다. 시험용 서버와 전용 시뮬레이터를 종료하고 제거했습니다.
