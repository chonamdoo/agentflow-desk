# v2 #99 설치 경고 수정 — 로컬 검증

대상은 Rust `chonamdoo/agentFlow`다. 로컬 main `7749d61` 위에서 #99의 exclude 오탐만 수정했다. v1 제품 코드는 변경하지 않았다. 원래 `2acf052` 작업 트리의 여섯 dirty 파일은 그대로 보존하고 필요한 patch를 별도 worktree에 적용했다.

`git check-ignore -v`는 `!` 부정 패턴에 일치한 경로도 출력한다. 최종 제외 규칙이 부정 패턴인 경로는 경고하지 않고 실제 제외 규칙은 파일·줄·패턴·경로를 계속 보고한다. NUL 구분 입출력으로 pattern/path 경계를 보존하며 tracked `.gitignore`와 사용자 exclude 줄·종료 코드는 바꾸지 않는다. 정본 §32.6, 원장 #270 유지.

- 기존 receipt 바이너리에서 신규 black-box guard 두 개가 모두 실패(RED)했다.
- 수정 release의 `tests/test_install.py`는 Python 3.11·3.12·3.13 각각 **91 passed, 0 skipped**다.
- fmt, clippy workspace/all-targets `-D warnings`, Rust workspace **355 passed**를 확인했다.
- 승인·receipt·takeover·hook 결속 집중 통합 guard **51 passed**를 수정 바이너리로 재확인했다(별도 pytest 집합이며 Rust 개수에 합산하지 않음).

전체 install 검사 중 기존 schema 개수를 4로 고정한 guard도 발견했다. `command-request.schema.json` 추가 전의 단정이 남은 테스트 문제이며 이전 `ecb20a9` 바이너리에서도 재현했다. 현재는 다섯 자산의 이름 집합을 명시하고 설치 pin 집합·각 파일 digest를 독립 대조한다. 단순히 개수 검사를 없애거나 pin 검증을 약화하지 않았다.

이번 결과는 설치와 그 경로를 사용하는 집중 guard의 검증이다. 호스트 Landlock `ENOSYS`에서 전체 sandbox CI가 통과했다거나 Mac 실측·공식 배포가 완료됐다고 주장하지 않는다. #99의 무토큰 render 안내 항목은 별도 잔여 요구다. 개발·통합 정본은 v2 #12이며 Mac 검증은 개발 뒤 사용자가 수행한다.
