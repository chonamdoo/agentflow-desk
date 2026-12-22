# Factory 병합 검토에 로컬 검증 결과 연결하기

이 기능은 선택 사항이다. 서버 프로세스에서 `AFDESK_FACTORY_EVIDENCE_DIR`을 설정하면 해당 서버의 모든 프로젝트에 적용된다. 서버를 시작할 때 설정을 읽는다. 이 저장소의 빌드와 회귀 여정을 실행할 수 있는 전용 호스트에서만 켠다.

## 프로젝트별 자동 검증

관리하는 저장소의 깨끗한 작업 사본에서 설치한다. 기본 Desk 데이터 폴더를 쓰는 로컬 프로젝트가 대상이다. 프로젝트 ID는 Desk에 등록된 값을 쓴다. 실행 파일은 검토한 빌드를 지정한다. 설치에는 Node.js, Git, GitHub CLI와 로그인된 구독 CLI 두 개가 필요하다.

```sh
node tools/local-verification/verify.mjs install "$PROJECT_ID" "$TOOLS_BIN"
git af-verify "$PR_NUMBER" "$RUN_ID"
git af-verify check "$PR_NUMBER" "$RUN_ID"
```

- PR 작업 사본에서 검증 명령 한 번으로 두 검토와 서버 시험을 실행한다. 검사 대상은 현재 저장소와 같은 곳에서 등록한 기본 브랜치 대상의 열린 PR이다. 승인된 코드만 실행하고 검토자에게 전달해도 되는 파일인지 먼저 확인한다. 포크와 민감 파일, 정책 변경은 보류한다.
- Factory 실행에는 실제 실행 ID를 넣는다. 일반 PR은 ID를 생략하면 `pr-번호`로 기록한다. 이 값은 원장의 실행을 만들지 않는다. 검사 결과는 GitHub의 `AgentFlow/local-verification` 상태에 표시한다. 일반 푸시와 GitHub 병합 규칙은 바꾸지 않는다.
- 리뷰는 최초 1회와 재검토 최대 2회로 제한한다. `MAX_REVIEW_ROUNDS = 3`과 `MAX_FACTORY_FIX_ATTEMPTS = 2`를 유지한다. 두 검토자가 유효한 응답을 모두 제출해야 검토 라운드가 완료된다.
- 한 라운드에서 검토자마다 최초 실행과 재시도를 합쳐 최대 2회 실행한다. PR 하나의 전체 실행 상한은 12회다. 프로세스를 시작하기 전에 서명 이력에 실행 시도를 저장한다. 중단하거나 재시작해도 사용한 시도 수는 유지한다.
- 한쪽 검토만 실패하면 실패한 검토자만 다시 실행한다. 다른 검토자의 수정 요청과 지적은 보존한다. HEAD, 공통 조상 또는 검토 목록의 해시가 바뀌면 부분 승인을 다시 쓰지 않는다. 이미 사용한 라운드와 실행 시도는 그대로 둔다. 대상 변경 전에 접수된 수정 요청은 미해결 지적으로 남는다. 새 대상에서 두 검토자가 모두 승인해도 그 라운드 결과는 수정 요청으로 처리한다.
- 수정 요청이 오면 결함을 고쳐 푸시하고 같은 명령을 실행한다. 후속 검토에서는 직전 완료 검토 이후의 변경과 검토자별 미해결 지적을 전달한다. 공통 조상이 달라지면 전체를 다시 확인한다.
- 실행 한도를 소진하면 `infra_human_review_required`로 중단한다. 세 번째 완료 검토에서도 합의하지 못하면 `human_review_required`로 중단한다. 두 경우 모두 사람이 판단한다.
- 같은 검토 대상에서 빌드만 실패하면 두 승인을 재사용한다. 실행별 회귀 시험은 다시 수행한다. `af` 코어 계약 §15.2와 §16.3.1은 변경하지 않는다.
- 서명에는 PR과 기준 커밋, 검사 커밋, 실행과 시점이 포함된다. 유효 기간은 24시간이다. 대상이 바뀌면 재검증한다. 기존 병합 대기를 취소하지 않는다.
- `check`는 모델 호출과 빌드 없이 현재 PR, 작업 사본, 서명된 최신 검토 이력과 검증 결과를 대조한다. 결과의 유효 기간을 연장하지 않는다. 수정 파일, 스테이징된 변경이나 Git이 무시하지 않는 미추적 파일이 있으면 `dirty_checkout`으로 중단한다. 변경을 보존하고 같은 커밋의 깨끗한 작업 사본에서 다시 확인한다.
- PR이 가리키는 기준 커밋과 대상 브랜치의 최신 커밋이 다르면 `base_changed`로 중단한다. PR의 기준과 최신 브랜치가 일치하는지 확인한 후 다시 검증한다.
- 같은 PR과 커밋을 여러 실행에서 확인하면 기존 두 승인을 재사용할 수 있다. 검토 범위와 기준을 다시 확인한다. 회귀 시험은 실행마다 진행한다. 각 실행의 서명과 유효 기간은 독립적이다. 현재 서명된 검토 이력이 승인한 경우에만 이전 형식의 서명된 단일 결과도 검증할 수 있다.
- 같은 커밋을 재검증하는 동안에는 완료 확인을 보류한다. 검증이 실패하면 그 커밋의 기존 성공 기록도 인정하지 않는다. 다음 검증이 성공해도 앞서 무효화한 실행은 다시 검증해야 한다. 결과 파일이 없거나 실행별 기록이 맞지 않으면 `not_current`로 거부한다. 조회만으로 서버의 실행별 검증과 GitHub 상태를 갱신하지 않는다.
- 검증 도구와 서명 키는 사용자 홈의 `.local/state/agent-flow/afdesk/<프로젝트 해시>`에 둔다. 공개키와 결과는 `.agentflow-desk/verified-projects/<프로젝트 해시>`에 둔다. 이 디렉터리가 존재하면 새 서버의 해당 프로젝트는 서명 확인을 우선한다. 같은 계정의 임의 코드 실행을 방어하지 못한다. 다른 서버나 데이터 폴더에는 자동 적용되지 않는다.
- 해제하려면 해당 프로젝트의 공개키 폴더를 검증 경로 밖으로 옮기고 `git config --local --unset alias.af-verify`를 실행한다. 개인키는 외부에 공유하지 않는다. 저장소 단위 설정이라 다른 프로젝트와 서버의 전역 설정은 유지된다.

## 완료 확인과 병합

깨끗한 PR 작업 사본에서 실행한다. 작업 ID는 생략할 수 없고 검증 때와 같아야 한다. 공급자는 작업을 맡은 `claude`, `codex`, `agy` 중 하나다.

```sh
git af-verify complete codex "$PR_NUMBER" "$RUN_ID"
git af-verify merge codex "$PR_NUMBER" "$RUN_ID"
```

- `complete`는 `check`와 같은 검사에 공급자와 작업 ID를 묶는다. 종료 코드 0만 통과다. `merge`는 다시 검사한 뒤 그 커밋만 스쿼시 병합하고 결과를 대조한다. 실행 전에 [병합 순서](#병합-순서)를 읽는다. 둘 다 원장의 `run.done`을 확인하지 않는다.
- 설치는 `verify.mjs`, `isolation.mjs`, `metrics.mjs`, `af-desk-tools`의 해시를 서명해 고정한다. 누락(`missing_integrity_pin`)이나 불일치(`integrity_mismatch`)면 집계를 포함해 `install`을 뺀 모든 명령을 거절한다. 이전 설치본이거나 네 파일이 바뀌었으면 검토를 마치고 병합된 커밋에서 재설치한다. 설치는 원본의 검토 여부를 확인하지 않으므로 검토 중인 PR에서 설치하지 않는다. `TOOLS_BIN`은 같은 커밋에서 `cargo build --locked --release --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools`로 만든다.
- `complete.sh`, `managed-task.mjs`, 종료 훅은 고정하지 않는다. 이 파일을 바꾸는 PR은 위 명령으로 직접 확인한다.
- 검증은 임시 폴더, 빌드와 캐시 경로, 접속 포트를 실행마다 나눈다. 충돌을 줄이는 설정이며 샌드박스가 아니다.

### 관리 대상 작업

감독자는 `AF_VERIFY_PROJECT`(설치할 때 쓴 프로젝트 ID), `AF_VERIFY_PR`, `AF_VERIFY_TASK`를 해당 작업의 실행 환경에만 둔다. 하나라도 있으면 빈 값이어도 관리 대상이다. 셸 프로필, IDE 설정, `.claude/settings.json`, 리뷰나 다른 작업의 세션에는 넣지 않는다.

| 값 | 종료 훅과 `complete.sh` | `git af-verify` | `managed-task.mjs` |
|---|---|---|---|
| PR, 작업 ID | 필수 | 관리 대상이면 필수. 없으면 `missing_managed_context` | 관리 대상이면 필수. 없으면 `incomplete_context` |
| `AF_VERIFY_PROJECT` | 필수 | 생략 가능. 빈 값은 `missing_managed_context` | `--project`가 항상 필수. 환경 변수는 생략 가능하고 빈 값은 `incomplete_context` |
| 대상이나 프로젝트가 다름 | 거절 | `managed_target_mismatch` | `context_mismatch` |
| `AF_VERIFY_REQUIRED` 없음 또는 `0` | 세 값이 모두 없을 때만 일반 세션 | 왼쪽과 같음 | 왼쪽과 같음 |
| `AF_VERIFY_REQUIRED=1` | 관리 대상 | 관리 대상 | 관리 대상 |
| `AF_VERIFY_REQUIRED`가 빈 값, `true` 등 | 훅이 관리 대상으로 처리 | 관리 대상으로 처리 | `invalid_context` |

`0`은 세 값 중 하나라도 있으면 검사를 끄지 못한다. 잘못된 값은 일반 세션으로 바뀌지 않는다. 감독자는 `1`만 쓰거나 변수를 두지 않는다.

세션 안에서는 `sh tools/local-verification/complete.sh codex`로 확인한다. 저장소의 `alias.af-verify`는 작업 사본끼리 공유하는 값이라 믿거나 실행하지 않는다. 값이 `AF_VERIFY_PROJECT`의 설치 경로와 현재 `node` 경로로 만든 값과 정확히 같을 때만 그 경로의 검증기를 직접 실행한다. 다른 프로젝트, 바뀐 별칭, 설치 때와 다른 `node`는 실행 전에 거절한다. `node` 경로가 바뀌었으면 위 기준대로 재설치한다. 세션의 `HOME`과 `PATH`는 감독자가 정한 값으로 믿는다.

감독자는 여러 작업을 한 번에 확인한다. 항목은 `공급자:PR:작업 ID@작업 사본의 절대 경로`다. `AF_BIN`은 이 저장소 밖의 `af` 실행 파일이다.

```sh
AF_BIN=/absolute/path/to/af node tools/local-verification/managed-task.mjs done --project "$PROJECT_ID" \
  "claude:123:run-a@/work/pr-123" "codex:124:run-b@/work/pr-124"
```

- `evidence.state: accepted`는 서명된 로컬 결과가 현재 커밋과 맞는다는 뜻이다. 작업 완료는 아니다.
- `runDone.state: confirmed`는 원장의 실행이 완료됐고 공급자와 커밋이 같으며 요약의 검증이 모두 `green`이라는 뜻이다. 원장에 PR이 있으면 그 주소도 대조한다.
- 둘 다 맞아야 `complete: true`다. 확인할 수 없는 값은 통과시키지 않고 `blocked`와 `reason`으로 알린다. 예를 들어 `af_unavailable`, `provider_unbound`, `summary_unverified`가 있다. 아직 실행 중이면 `pending`이다.
- 모든 작업이 통과하면 종료 코드 0, 하나라도 아니면 1, 요청이 잘못됐으면 2다. `done` 대신 `evidence`를 쓰면 로컬 결과만 본다. 열린 PR만 받으므로 병합 전에 실행한다. 원장에는 쓰지 않는다.

공통 종료 훅(`tools/dev-stop-hook.sh`)은 Claude(`.claude/settings.json`), Codex(`.codex/hooks.json`), agy(`.agents/hooks.json`)에서 같은 규칙으로 동작한다. 일반 대화와 작은 문구 수정에는 검사도 모델 호출도 추가하지 않는다. `AF_DESK_DEV_HOOKS=1`을 선택하면 스테이징 린트와 지침 안내를 실행한다. 관리 대상 세션에서는 이 선택과 관계없이 `complete.sh <provider>`로 완료를 확인한다.

실패 처리는 세 가지다.

- 고칠 수 있는 실패는 프로바이더와 세션 식별자별 횟수를 `git rev-parse --git-dir` 아래에 저장해 최대 3번 막고, 4번째에는 미검증으로 세션을 놓아준다.
- 직전 차단과 `HEAD`, 인덱스·작업 트리 상태, 실패 이유가 모두 같으면 남은 횟수를 쓰지 않고 바로 미검증으로 놓아준다.
- 검증기 미설치·서명·프로젝트 불일치·잘못된 환경값처럼 세션에서 고칠 수 없는 실패(`complete.sh` 종료 코드 3)와 손상된 이벤트·식별자 누락·손상된 횟수 파일은 재시도 없이 바로 미검증으로 놓아준다.

agy 어댑터는 내부 오류와 시간 초과를 포함해 항상 종료 코드 0과 유효한 JSON으로 답하며, `continuationActive`로 횟수를 판단하지 않는다. 세션 종료는 완료가 아니다. 공급자와 관계없이 감독자가 `managed-task.mjs`와 `managed-run.mjs`로 확인한다.

### 병합 순서

병합은 세션이 끝난 뒤 감독자가 따로 한다. 관리 대상 세션에는 `merge`를 맡기지 않는다. 종료 훅은 열린 PR만 인정한다. 세션 중에 병합하면 검증된 작업도 `pr_mismatch`로 막히고 미검증으로 끝난다.

1. 세션이 `complete.sh`를 통과하고 종료한다.
2. 감독자가 `managed-task.mjs done`을 실행하고 보고를 보관한다. `complete: true`인 작업만 다음으로 넘긴다.
3. 그 작업 사본에서 `git af-verify complete`를 실행하고 출력의 `head`와 `base`를 보관한다.
4. `git af-verify merge`를 한 번 실행한다. 종료 코드 0과 `merged: true`를 확인하고 `mergeCommit`을 기록한다.

병합된 PR은 `check`, `complete`, `done`이 모두 거절한다. 정상 동작이며 닫힌 PR은 새 검증 결과가 아니다. 완료 근거는 2번 보고와 4번 출력이다. 2번보다 먼저 병합됐다면 미검증으로 보고한다.

### 병합 잠금과 불확실한 결과

같은 설치본에서는 프로젝트마다 `merge`를 하나씩 실행한다. 겹친 명령은 병합을 시도하지 않고 `merge_in_progress`로 끝난다. 앞선 병합으로 기준이 바뀐 PR은 다시 검증한다.

이 잠금은 GitHub 화면, 다른 호스트, 직접 푸시를 막지 못한다. 그래서 `merge`는 병합 커밋의 유일한 부모가 검증한 `base`인지 대조한다. 끼어든 변경을 발견할 뿐 막거나 되돌리지 않는다.

| 오류 | 뜻 |
|---|---|
| `merge_not_confirmed` | 병합을 확인하지 못했다. 이미 병합됐거나 늦게 반영될 수 있다 |
| `merged_unverified_do_not_retry:<커밋>` | 병합됐지만 커밋이나 부모가 검증한 값과 다르거나 확인하지 못했다. 커밋을 모르면 뒤의 값이 없다 |

두 오류가 나오거나 `merge`가 도중에 강제로 끝나면 **다시 실행하지 않는다**. 먼저 GitHub의 실제 상태를 읽는다.

```sh
gh api "repos/$REPO/pulls/$PR_NUMBER" --jq '{merged, head: .head.sha, branch: .base.ref, commit: .merge_commit_sha}'
gh api "repos/$REPO/git/commits/$MERGE_COMMIT" --jq '[.parents[].sha]'
```

- `merged: true`이고 `head`가 같으며 부모가 보관한 `base` 하나뿐이면 검증한 조합이 병합된 것이다. 직접 확인한 값을 기록한다.
- `head`나 부모가 다르면 검증하지 않은 조합이 들어간 것이다. 완료로 보고하지 않는다. 다른 병합을 멈추고 사람이 기본 브랜치의 검증이나 되돌리기를 결정한다.
- `merged: false`일 때의 `commit`은 병합의 증거가 아니다. 사람이 병합되지 않았음을 확인한 뒤 2번부터 다시 한다.
- 조회하지 못하면 확인할 때까지 미확인으로 둔다.

강제 종료나 전원 차단 뒤에는 잠금이 남을 수 있다. 자동으로 지우지 않는다. 위치는 검증 도구 폴더의 `merge.lock`과 `pr-<번호>.json.lock`(`verification_in_progress`)이다. `owner` 파일의 첫 값이 프로세스 번호다.

1. `ps -p <번호> -o command=`로 그 프로세스가 `verify.mjs`인지 본다. 번호는 재사용될 수 있다. `owner`가 없으면 실행 중인 `verify.mjs`를 모두 확인한다.
2. `verify.mjs`나 그 명령이 띄운 `gh pr merge`가 실행 중이면 기다린다. 종료시키거나 잠금을 지우지 않는다.
3. 둘 다 없으면 위 명령으로 PR 상태를 먼저 확인한다. 그다음 해당 잠금 폴더 하나만 지운다.

화면이나 API의 동작 확인은 [QA 스킬](../../skills/desk/qa/1.1.0/SKILL.md)을, 집계와 개입 기록은 [로컬 검증 결과 읽기](../../tools/local-verification/README.md)를 따른다. 둘 다 서명된 결과를 대신하지 않는다.

## 서버 전체에 적용하는 수동 검증

1. 신뢰한 커밋을 별도 작업 사본에 체크아웃한다. 프로젝트 루트에서 실행한다. 다른 작업과 빌드 디렉터리를 공유하지 않는다.
2. 서버와 검증 도구에 같은 절대 경로를 지정한다. 저장소 밖에 소유자만 접근하는 전용 폴더를 만든다. 심볼릭 링크는 사용하지 않는다.
3. Factory에서 프로젝트 ID, 실행 ID, 현재 PR 커밋을 확인한다. 기준 브랜치를 최신으로 가져온다.
4. 아래 계획에서 `head_sha`가 PR과 일치하는지 확인한다. `base_sha`는 공통 조상이다. PR의 실제 대상 브랜치로 계산한 공통 조상과 파일 목록을 대조한다. 임의의 중간 커밋으로 범위를 줄이면 앞선 변경이 빠진다. 도구는 PR의 대상 브랜치를 원격에서 조회하지 않는다.

```sh
export AFDESK_FACTORY_EVIDENCE_DIR="$HOME/.af-local-readiness"
mkdir -m 700 "$AFDESK_FACTORY_EVIDENCE_DIR"
af-desk-tools verify-change --plan origin/main
```

5. 다른 모델 계열의 두 세션에 같은 계획과 `git diff <base_sha> <head_sha>`를 따로 준다. 상대의 답과 구현자의 결론은 전달하지 않는다. 각자 [검토 제출 양식](../../REVIEW.md)에 맞춰 JSON 파일 하나를 저장소 밖에 작성한다. 최상위에 계획의 `manifest_sha256`을 추가한다. `head_sha`, `round`, 검토한 모든 경로의 `coverage`와 고유한 `reviewer.session`이 필요하다. 실제로 검토한 파일만 표시한다.
6. 두 검토가 끝나면 실제 ID와 파일 경로로 실행한다.

```sh
af-desk-tools verify-change origin/main "$PROJECT_ID" "$RUN_ID" "$LEFT_JSON" "$RIGHT_JSON"
```

도구는 해당 실행과 커밋의 이전 성공을 지운다. 기본값은 첫 라운드다. 후속 검토는 계획과 실행에 같은 `--round N`을 지정한다. `--round N`은 실제 리뷰 라운드이며, 검토자별 실행 시도는 이 인자를 바꾸지 않는다. 전체 검토 이력을 확인한 경우에만 사용한다. 변경 요청이나 후속 라운드를 첫 승인으로 바꾸지 않는다. 검토 상한은 3회다. 후속 검토가 필요하면 기존 검토 절차에서 사람이 판단한다. 자동으로 승인하거나 우회하지 않는다.

린트와 정책 모델, 설계 일치 검사, 서버와 실행기 빌드에 이어 Git에 등록된 모든 회귀 여정을 실행한다. 실제 서버를 사용하고 모델 응답은 모의로 처리한다. 기준에 있던 여정 파일을 제거하면 검증이 중단된다. 결과에는 프로젝트와 실행, 커밋, 검사 수, 자료의 해시만 남긴다. 해시는 손상을 확인하는 값이다. 검토자 신원이나 실행 출처를 인증하지 않는다. 같은 계정의 프로그램은 결과를 위조할 수 있다. 신뢰하지 않는 코드나 외부 제출에 사용하지 않는다.

Factory는 기존 검사와 CI 판정 후 병합 대기로 전환할 때만 결과를 읽는다. 누락과 손상 시 검증 상태를 유지한다. 새 커밋에는 새 검증이 필요하다. 이미 병합 대기인 항목의 결과를 다시 취소하지 않는다. 원장의 완료 기록은 여전히 `run.done`만 인정한다. 최종 병합은 사람이 결정한다.

배포된 CI가 실행별로 같은 검증을 보장하면 로컬 보완 기능을 제거한다. 설정을 해제하고 서버를 재시작하면 이전 흐름으로 돌아간다.
