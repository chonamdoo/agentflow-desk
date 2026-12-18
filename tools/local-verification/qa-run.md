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

- `base`, `head`는 40자리 커밋이다. `cwd`는 `head`를 체크아웃한 깨끗한 작업 폴더다.
- `evidence`는 작업 폴더 밖에 있는 기존 폴더다.
- `handlers`는 개발자가 직접 작성한 함수다. PR이나 이슈의 문자열을 명령으로 실행하지 않는다. `command`는 재현용 기록이며 실행하지 않는다.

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
| `other_head`, `dirty_checkout`, `record_changed:*`, `environment_changed`(검사를 실행하지 않음) | `blocked` |
| `checkout_changed`, `selection_blocked`, `deferred_to_final:*` | `blocked`. 실패가 있으면 `request-changes` |
| `qa_selection`, `qa_digest`, `qa_procedure`(명시한 QA 요청만) | `blocked`. 실패가 있으면 `request-changes` |
| `no_required_checks` | `blocked`. 실행한 검사가 없다는 뜻이다 |

`green`은 기록에 있는 검사가 모두 통과했다는 뜻이다. 병합 승인이 아니다. `existingChecks`를 넣은 기록은 그 검사까지 연결해야 `green`이 된다. 일반 문서처럼 추가 검사가 없으면 `record.selection.extra`를 확인하고 호출을 생략한다.

## QA 지침 전달과 자기 보고

`session`은 `{ provider, live, selected, loadedReceipt, delivered, reported }`다. 형식은 `qa-behavior-replay.mjs`와 같다.

- 명시한 QA 요청(`select`의 `explicitQa: true`)만 지침 전달 근거를 요구한다. 실제 로드 기록과 실제 전달 원문을 넣는다. 없으면 넣지 않는다.
- `reported`는 `selfReport`에 따로 남는다. 판정에 쓰지 않는다.
- `session`에 실행 결과를 넣으면 거절한다. 전달 원문은 저장하지 않는다.

## 근거와 재사용

- `binding`에 기준·대상 커밋, 변경 내용 해시, 환경, 선택 규칙 해시, 실행기 해시를 남긴다. 검사별 `fingerprint`에는 핸들러의 코드, 입력과 `tools`도 들어간다.
- `qa-검사-지문-*/result.json`에 검사별 관측값이 있다. `qa-report-*.json`에는 건수, 사유와 근거 경로, SHA-256만 있다.
- 같은 프로세스에서 같은 `handlers` 객체, 작업 폴더, 근거 폴더와 지문으로 실행 중인 검사는 결과를 공유한다. `counts.shared`에 남는다. 끝난 결과는 재사용하지 않는다.

## 제약

- 핸들러는 신뢰한 코드로 취급한다. 거짓 건수는 감지하지 못한다.
- 핸들러 밖의 변수와 외부 도구는 자동으로 지문에 들어가지 않는다. `tools`에 적는다.
- 시간이 초과되면 `signal`만 중단 상태로 바꾼다. 핸들러가 자신이 시작한 작업을 멈춰야 한다.
- Git이 무시하는 파일의 변경은 감지하지 못한다.
- 다른 프로세스끼리는 실행을 공유하지 않는다.
