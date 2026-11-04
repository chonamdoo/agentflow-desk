# 원격 Claude 인계 — 사용자 추가 지시

사용자가 후보 `4834974`도 푸시해 Claude가 볼 수 있게 요청했다. 이 요청에 따라 아래 두 인계 브랜치의 발행만 허용됐다. 이전 2026-12-02 전 코드/PR 발행 중단 규칙의 이번 전달 예외이며, main 병합·개발 재개·추가 코드 발행·배포·Claude 자동 실행을 허용하는 지시가 아니다.

| 역할 | 원격 브랜치 | 기준 |
| --- | --- | --- |
| 검증된 실행 코드와 상세 인계 | `handoff/claude-20261105` | 기존 로컬 main `b328ae29f7f99821843c2254c3c4b0dd7b59f0e1` + 전달 안내만 |
| 미수용 N1 후보 원본 | `handoff/n1-candidate-4834974` | 정확히 `4834974723ca4e5005a903f16ba7e9100a085852` |

이 인계 브랜치의 실행 소스는 검증 기준 `62d3f0c2cc4253971ad14637da62b584a40222ec`와 동일하다. N1 후보는 실행 코드에 합치지 않았다. 원격 main은 이번 전달로 변경하지 않는다. 후보 브랜치 자체에서 곧바로 개발하면 최신 T13 등 다른 계보의 검증된 변경을 놓칠 수 있다.

## Claude의 출발점

새 사용자가 개발 재개를 명시한 뒤 다음과 같이 별도 폴더/작업 브랜치를 사용한다. 기존 더러운 checkout을 reset/clean 하지 않는다.

```sh
git clone --branch handoff/claude-20261105 https://github.com/chonamdoo/agentFlow.git agentFlow-v2-claude
cd agentFlow-v2-claude
git fetch origin handoff/n1-candidate-4834974
git rev-parse origin/handoff/n1-candidate-4834974
# 반드시 4834974723ca4e5005a903f16ba7e9100a085852인지 확인한다.
```

`CLAUDE.md`, `AGENTS.md`, 이 폴더의 `CLAUDE_HANDOFF.md`, `README.md`, 최신 Opus recheck 원문과 단일 이슈 #12를 읽는다. 새 세션에서 재개 지시를 받은 경우에만 별도 작업공간에 후보를 결합한다.

```sh
git worktree add -b fix/n1-security-resume ../agentFlow-n1-security origin/handoff/claude-20261105
cd ../agentFlow-n1-security
git merge --no-ff --no-commit origin/handoff/n1-candidate-4834974
```

이는 검토용 로컬 결합이며 보안 수용·main 병합이 아니다. T13 등 기존 변경을 보존한다. 정본과 충돌을 확인하지 않고 merge를 확정하거나 보호 조건을 느슨하게 만들지 않는다.

우선 미해결 R1(등록 open/read의 비부재 오류를 부재로 처리하는 경로), R2(signal sentinel 시험이 supervisor 자신의 자식인 측정 결함)를 실제 실패→수정 대조로 검증해야 한다. 정상 폴더를 이름만으로 막았던 F1 회귀를 재도입하지 않는다. U1의 OS metadata 가정과 미측정 항목은 실제 근거 전까지 Unknown으로 유지한다.

전체 증거 묶음과 Git bundle은 별도 전달용 파일로만 제공된다. 저장소에는 선별 증거와 비활성 패치가 들어 있으며, 대형 증거 archive·OS image·toolchain·자격증명은 푸시하지 않았다. 원본 pytest94 fixture는 삭제돼 있고 94-95 archive는 부분 파일이다. 원본 복원이나 최신 OS 검증 완료로 표현하지 않는다. 최신 원격 위치와 SHA는 이슈 #12의 발행 기록을 따른다.
