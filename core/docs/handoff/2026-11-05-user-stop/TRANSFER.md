# 다른 Claude 환경으로 전달

이 단계는 소스·기록 전달이며 개발 재개 명령이 아니다. 사용자가 새 Claude 세션에서 재개를 명시해야 한다.

1. `agentFlow-v2-claude-handoff.bundle`, `agentFlow-v2-evidence.tar.gz`, `PACKAGE.json`, `START_PROMPT_KO.txt`를 같은 전달 폴더에 둔다.
2. `PACKAGE.json`의 SHA-256을 확인한다. 인증 상태나 비밀번호는 전달하지 않는다.
3. 기존 더러운 checkout을 건드리지 않고 새 폴더에 bundle을 clone한다:

```sh
git clone -b main /절대경로/agentFlow-v2-claude-handoff.bundle agentFlow-v2-claude
cd agentFlow-v2-claude
git log -1 --oneline
git remote -v
```

bundle clone의 origin은 로컬 bundle 경로다. GitHub main으로 덮어쓰거나 push하지 않는다. 모든 후보 SHA는 bundle에 들어 있으므로 source4834974를 조회할 수 있다. 원격 발행 중단은 여전히 적용된다.

4. 증거가 필요하면 저장소 밖 별도 폴더에 archive를 풀고 `FILES.json`과 원시/후보/부분 archive 구분을 읽는다. archive의 OS image/toolchain은 제공되지 않으며, 현재 공간 부족 환경을 그대로 복제하지 않는다.
5. 프로젝트 폴더에서 Claude Code를 열고 `START_PROMPT_KO.txt`를 사용자 요청으로 전달한다. CLI 모델/구독 로그인은 그 환경의 사용자 설정을 사용한다. 준비 과정에서 Claude를 자동 실행하지 않았다.

현재 원본 `/workspace/agentFlow`의 수정6개 파일은 별도 `original-worktree-dirty.patch`로 전달 패키지에 보존한다. 이 패치는 base2acf052의 원본 사용자 수정이며 이미 통합된 구현과 중복될 수 있다. 새 main에 자동 적용하지 않는다.
