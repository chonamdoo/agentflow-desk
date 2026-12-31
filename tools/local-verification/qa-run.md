# 추가 QA 검사 실행 (`qa-run.mjs`)

`qa-shadow.mjs`가 고른 추가 검사를 로컬에서 실행하고 근거를 남긴다. 모델과 네트워크를 쓰지 않는다. `verify.mjs`의 `check`, `complete`, `merge` 판정에는 연결하지 않았다. 결과의 `authoritative`는 항상 `false`다.

## 사용

```js
import { select } from './qa-shadow.mjs'
import { runQa, summary } from './qa-run.mjs'

const record = select({ base, head }, cwd)
const report = await runQa({ record, cwd, handlers, evidence, session: null })
console.log(JSON.stringify(summary(report)))
```

- `base`, `head`는 40자리 커밋이다. `cwd`는 `head`를 체크아웃한 깨끗한 작업 폴더다. Git 설정(`core.worktree`)이 다른 폴더를 가리키면 `wrong_worktree`로 거절한다.
- `evidence`는 작업 폴더 밖에 있는 기존 폴더다.
- `handlers`는 개발자가 직접 작성한 함수다. PR이나 이슈의 문자열을 명령으로 실행하지 않는다. `command`는 재현용 기록이며 실행하지 않는다.

## 명령으로 실행하기 (`qa-execute.mjs`)

관리 작업을 시작하기 전에 감독자가 지정한 `AF_VERIFY_PROJECT`, `AF_VERIFY_PR`, `AF_VERIFY_TASK`로 `sh tools/local-verification/complete.sh --preflight claude`를 실행한다. 공급자 자리에 `codex`, `agy`도 쓸 수 있다. 현재 Node 경로, 설치 경로, 프로젝트, 서명과 QA 파일을 확인한다. `installed: true`는 설치 확인만 뜻한다. 실패하면 [병합된 버전 설치 절차](../../docs/qa/factory-readiness.md)를 확인한다.

관리 작업에서 선택, 실행, 기록을 한 번에 한다. 깨끗한 대상 커밋의 작업 폴더에서 실행한다.

```sh
node tools/local-verification/qa-execute.mjs run --base BASE_SHA --head HEAD_SHA --evidence /absolute/folder --provider claude --task TASK_ID
```

- 다섯 값이 모두 필요하다. 선택 옵션 `--concurrency <1|2|3|4>`로 제한 병렬도를 지정할 수 있다(기본값 `2`, 최대 `4`, 직렬 `1`, `AFDESK_B_OFF=1` 또는 `AF_B_OFF=1`이면 직렬 `1`과 중복 억제 비활성). `--base`는 `--head`의 조상이어야 한다. 다른 체크아웃에서 실행하면 `foreign_checkout`으로 거절한다.
- 검사는 파일 안의 고정 목록 `catalog`에서만 고른다. 핸들러 경로, 모듈, 명령 문자열을 입력으로 받지 않는다.
- 선택은 항상 최종 단계 기준이다. 같은 대상의 파일이 여러 개 바뀌어도 검사별로 한 번만 실행한다.
- 격리된 임시 폴더(`per-scratch`), 자원 잠금(`locks`), 취소 신호(`AbortSignal`)를 갖춘 읽기 전용·순수 검사만 제한 병렬로 겹쳐 실행한다. 변이 검사(`mutation`)와 상태를 공유하는 검사(`sidebar`)는 항상 직렬로 실행한다. 보고서의 `checks` 순서는 항상 결정론적으로 유지한다.

| `state` | 종료 코드 | 뜻 |
|---|---|---|
| `passed` | 0 | 선택한 추가 검사가 모두 실행되고 통과했다 |
| `not_needed` | 0 | 일반 문서처럼 추가 검사가 없다. 체크아웃만 확인했다 |
| `held` | 1 | 실패, 실행 불가, 연결하지 않은 검사, 커밋 불일치가 있다 |
| 없음 | 2 | 입력이나 환경이 잘못돼 시작하지 않았다. 사유는 표준 오류에 있다 |

- `uncovered:검사:경로`는 그 파일을 확인하는 검사가 없다는 뜻이다. 하나라도 있으면 어떤 검사도 시작하지 않는다.
- `selector_weakened`는 검증 도구를 바꾼 커밋이 다섯 검사를 모두 고르지 않았다는 뜻이다.
- `requiredChecks`는 이 명령이 실행하지 않은 기존 필수 검사다. `passed`여도 그대로 실행한다.
- `metrics`에는 검사 건수, 시간(`probeMs`, `wallMs`, `totalMs`), 병렬 겹침(`concurrency`, `maxOverlap`, `overlappedChecks`), 같은 턴 순수 중복 억제 건수(`duplicateChecksSuppressed`, `duplicateProbesSuppressed`)가 있다. 모델을 호출하지 않으므로 `modelCalls`는 0이고 `tokens`는 `null`이다.

선택기와 실행 명령은 실제 Node 시험과 선택 규칙 검사를 실행한다. 완료 어댑터와 종료 훅은 실제 종료 코드, 반복 종료, 검사 무력화를 확인한다. 사이드바 표시 변경에는 웹 렌더링 시험도 필요하다. 추가 검사가 필요한 경로 중 연결하지 않은 파일은 `held`다. 대상을 늘릴 때는 그 파일을 실제로 실행하는 검사를 `catalog`에 추가한다. `--base`가 작업의 실제 시작점인지는 확인하지 못한다.

## 피처맵 검사 범위

- 이슈별로 관련 화면만 검사한다. `qa-scope.mjs`의 `catalogScreens`에서 전용 파일과 대상을 연결한다. 같은 화면의 CSS와 JS가 함께 바뀌면 한 번만 실행한다. 파일 이름이 바뀌면 이전 경로도 확인한다.
- 공통 파일을 변경할 때는 위 명령에 `--screens updates,look`처럼 관련 화면 이름을 쉼표로 구분해 붙인다. 전용 파일과 같이 바꿔도 공통 파일의 대상은 직접 지정한다. 자동으로 찾은 화면과 합쳐서 한 번씩 확인한다. 관리 도구 `managed-run.mjs`의 `run`과 `finish`도 `--evidence "$folder"` 바로 뒤에 같은 옵션을 받는다. `run`에서는 제공자 인자 구분자 `--` 앞에 붙인다. 화면을 고르지 못하면 보류한다. 이름이 비었거나 조회한 대상과 다르거나 실행이 0건이어도 통과할 수 없다.
- 선별 검사는 지정한 화면의 동작과 해당 항목의 검색을 확인한다. 전체 피처맵은 모든 이슈의 개별 검증이 끝난 뒤 최종 통합본에서 [한 번만 검사한다](../../docs/design/nara/README.md). 자동 검사에서 전체 경로를 호출하지 않는다.

## 검사 연결

모든 항목은 `{ command, tools, probes: [...] }` 형식이다. `tools`에는 결과에 영향을 주는 도구의 버전이나 해시를 적는다.

| 검사 ID | `probes` 한 항목 | 판정하는 함수 |
|---|---|---|
| `focused`, `property`, 기존 검사 ID | `{ rules, run, timeoutMs?, shrink? }` | 선언한 규칙의 실행 건수와 실패 |
| `pair` | `observePair` 인자와 `shrink?` | `observePair` |
| `mutation` | `verifyMutation` 인자 | `verifyMutation` |
| `model` | `verifyModel` 인자 | `verifyModel` |

- `run(signal)`은 `{ checks: { 규칙: 실행 건수 }, failures: [{ rule, kind, subject? }] }`를 돌려준다. 판정값은 받지 않는다.
- `shrink(failures)`는 `{ events, replay, check, maxAttempts?, maxMs? }`를 돌려준다. 실패했을 때만 호출한다. 원본과 축소본은 검사 폴더에 저장한다.
- 기존 검사 ID도 같은 방식으로 연결할 수 있다. 연결하지 않으면 여기서 실행하지 않았다고 기록한다.

## 판정

| 사유 | 판정 |
|---|---|
| `failed:*`, `missing_evidence:*`(추가 검사의 핸들러 없음) | `request-changes` |
| `unavailable:*`(시간 초과, 예외, 잘못된 보고, 연결하지 않은 기존 검사) | `blocked` |
| `other_head`, `replaced_commit`, `dirty_checkout`, `record_changed:*`, `environment_changed`(검사를 실행하지 않음) | `blocked` |
| `checkout_changed`, `selection_blocked`, `deferred_to_final:*` | `blocked`. 실패가 있으면 `request-changes` |
| `qa_selection`, `qa_digest`, `qa_procedure`(명시한 QA 요청만) | `blocked`. 실패가 있으면 `request-changes` |
| `missing_turn`, `failed_turn`, `incomplete_turn`, `invalid_live` | `blocked`. 실패가 있으면 `request-changes` |
| `turn_other_run`, `turn_other_head`, `turn_other_provider`(다른 실행·커밋·공급자의 `turn`) | `blocked`. 실패가 있으면 `request-changes` |
| `no_required_checks` | `blocked`. 실행한 검사가 없다는 뜻이다 |

작업 폴더는 `qa-scope.mjs`와 같은 Git 조건으로 확인한다. `git replace`를 적용하지 않고 사용자·시스템 Git 설정을 읽지 않는다.

- 기준이나 대상 커밋이 `git replace`로 교체돼 있으면 `replaced_commit`이다.
- 추적하는 파일을 대상 커밋의 원본과 직접 비교한다. 인덱스 표시(`assume-unchanged`)로 숨긴 수정도 `dirty_checkout`이다. 일부 파일만 받은 sparse 체크아웃도 `dirty_checkout`이다.
- 비교에 쓰는 임시 인덱스는 `evidence`에 만들고 바로 지운다. 저장소의 인덱스는 바꾸지 않는다.

`green`은 기록에 있는 검사가 모두 통과했다는 뜻이다. 병합 승인이 아니다. `existingChecks`를 넣은 기록은 그 검사까지 연결해야 `green`이 된다. 일반 문서처럼 추가 검사가 없으면 `record.selection.extra`를 확인하고 호출을 생략한다.

## QA 지침 전달과 자기 보고

`session`은 `{ provider, runId, live, selected, loadedReceipt, delivered, reported, turn }`다. `runId`와 `turn`의 연결 정보는 `runQa`가 검사한다. 나머지 형식은 `qa-behavior-replay.mjs`와 같다.

- 명시한 QA 요청(`select`의 `explicitQa: true`)만 지침 전달 근거를 요구한다. 실제 로드 기록과 실제 전달 원문을 넣는다. 없으면 넣지 않는다.
- `reported`는 `selfReport`와 `modelClaim`(`source: 'model_claim'`, `authoritative: false`)에 따로 남는다. 실제 실행 결과인 `observations`(`source: 'observed'`)와 구분하며 판정에 쓰지 않는다.
- 프로브가 오래된 커밋(`head`/`build`), 모순된 판정·종료 코드·상태·실행 건수(`verdict`/`ok`/`exit`/`status`/`executed`), 잘못된 시간 제한(`timeoutMs <= 0`), 취소 신호를 반환하면 `stale_report`·`conflicting_report`·`invalid_timeout`·`cancelled`로 차단하며 통과시키지 않는다.
- `session`에 실행 결과를 넣으면 거절한다. 전달 원문은 저장하지 않는다.
- `live: true`면 `turn`이 필요하다. 형식은 `{ provider, runId, head, phase, isFinal, statusCode, reasonCode }`다. 응답 본문 같은 다른 필드가 있으면 `invalid_session`으로 거절한다.
- `turn`은 `phase: 'done'`, `isFinal: true`이고 두 코드가 비어 있어야 성공이다. `provider`와 `runId`는 `session`과, `head`는 기록의 대상 커밋과 같아야 한다.
- `runId`는 영문, 숫자, `_`, `.`, `:`, `-`로 된 200자 이하 값이다. 보고서에는 `qa.runId`와 성공 여부 `qa.turn`만 남는다.
- `turn`이 성공해도 검사 결과를 대신하지 않는다. `live: false`에서는 `turn`을 생략할 수 있다. 넣으면 같은 규칙으로 확인한다.

## 근거와 재사용

- `binding`에 기준·대상 커밋, 변경 내용 해시, 환경, 선택 규칙 해시, 실행기 해시를 남긴다. 검사별 `fingerprint`에는 핸들러의 코드, 입력과 `tools`도 들어간다.
- `qa-검사-지문-*/result.json`에 검사별 관측값이 있다. 관측값은 구조 그대로 저장한다. 오류와 실패의 문자열 `detail`만 500자로 줄인다. `qa-report-*.json`에는 건수, 사유와 근거 경로, SHA-256만 있다.
- 같은 프로세스에서 같은 턴(`provider`와 `runId`가 모두 일치하고 `live: false`)의 순수·읽기 전용(`dedup: true`) 검사만 입력·실행 환경·도구·격리 조건이 완전히 일치할 때 계산을 재사용한다. 서로 다른 공급자, 다른 실행 ID, `live: true` 작업, 변이·쓰기·행동 검사, 증거 파일 저장(`result.json`, `qa-report-*.json`)은 절대 공유하거나 중복 제거하지 않는다. 끝난 결과는 재사용하지 않는다. `execution`에 병렬 겹침(`maxOverlap`, `overlappedChecks`)과 중복 억제(`duplicateChecksSuppressed`, `duplicateProbesSuppressed`)를 남긴다.

## 제약

- `turn`과 `runId`는 호출한 쪽이 적은 값이다. 서로 맞는지만 확인하고 공급자 기록의 진위는 확인하지 못한다. `loadedReceipt`와 `delivered`에는 실행 ID가 없어서 다른 실행의 값을 찾지 못한다.
- 핸들러는 신뢰한 코드로 취급한다. 거짓 건수는 감지하지 못한다.
- 핸들러 밖의 변수와 외부 도구는 자동으로 지문에 들어가지 않는다. `tools`에 적는다.
- 시간이 초과되면 `signal`만 중단 상태로 바꾼다. 핸들러가 자신이 시작한 작업을 멈춰야 한다.
- Git이 무시하는 파일의 변경은 감지하지 못한다. `.gitignore`와 `~/.config/git/ignore`가 해당한다. `~/.gitconfig`의 `core.excludesFile`은 읽지 않으므로 그 규칙으로만 무시하던 파일은 `dirty_checkout`이 된다.
- 다른 프로세스끼리는 실행을 공유하지 않는다.

## 로컬 관리 작업

감독자는 검토한 작업 폴더의 최상위에서 아래 명령을 실행한다. 설치한 검증기가 쓰는 프로젝트 ID와 실제 PR 번호, 실행 ID를 넣는다. `AF_BIN`은 원장을 조회할 수 있는 실행 파일의 절대 경로다. 근거를 저장할 폴더는 작업 폴더 밖에 미리 만든다.

```sh
node tools/local-verification/managed-run.mjs run --project "$project" "claude:$pr:$run" --evidence "$folder" -- -p "$prompt"
node tools/local-verification/managed-run.mjs finish --project "$project" "claude:$pr:$run" --evidence "$folder"
```

`run`은 설치 상태를 확인하고 지정한 공급자에 검증 정보를 전달한다. `codex`와 `agy`도 해당 CLI의 인수를 `--` 뒤에 넣어 실행할 수 있다. 공급자 출력은 표준 오류로 보낸다. 감독자는 표준 출력의 JSON과 종료 코드를 함께 읽는다.

서명한 검증 결과와 같은 커밋의 원장 완료를 확인한 뒤 추가 QA를 실행한다. 마지막으로 대상과 완료 상태를 다시 확인한다. 종료 코드 0과 `complete: true`가 함께 있어야 완료다. 보류되면 원인을 처리하고 `finish`로 다시 확인한다. 이 명령은 모델을 호출하지 않는다. 일반 대화에는 적용하지 않는다.
