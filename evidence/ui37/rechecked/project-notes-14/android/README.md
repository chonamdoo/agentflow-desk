# Android 프로젝트 메모 실앱 확인

5267d76cc5c8b40e8fb1a6f1a8237732c5e23253

Android API 34, 360 × 740dp, 320dpi. 격리된 로컬 서버와 합성 프로젝트 두 개를 사용했습니다.

원본 FourTabShellRealServerE2eTest 1건 통과. 아래 메모 검증은 별도로 앱을 직접 조작해 확인했습니다.

1. [atlas-api의 빈 메모](note-atlas-api-light.png)
2. [키보드를 열고 합성 문자열 입력](typing-light.png)
3. [저장 후 확인 문구 표시](saved-light.png)
4. [닫기를 누르면 프로젝트로 복귀](closed-light.png)
5. [다시 열면 같은 메모 표시](reopened-light.png)
6. [앱 재시작 후 다크 모드에서 기존 메모 확인](note-atlas-api-dark.png)
7. [다크 모드에서 닫기](closed-dark.png)
8. [다른 프로젝트 atlas-web에서는 기존 메모 미노출](note-atlas-web-dark.png)

## SHA-256

- product.apk `63b653ebe2529a7fc859d4fdbaa05ed553e23d9722e0eba19da072dfbb57ccf4`
- test.apk `a742a2f5eab3a4d7c4c8a44e148fae76ebeaaa0459bae9178a8880fb885cf05d`
