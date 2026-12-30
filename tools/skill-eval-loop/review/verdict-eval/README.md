# 판정 평가 fixture 및 오프라인 채점기 (#4455)

공개 배포 기준의 비식별 합성 입력 6세트(150문항)를 중복 없이 편집·복원하고, 수동 응답 JSONL을 오프라인으로 채점하는 도구다. 모델을 호출하지 않으며 네트워크·CI와 연결하지 않는다.

## 파일 구성

| 파일 | 역할 |
| --- | --- |
| `cases.json` | 조건별 공통 프롬프트(`prompts`)와 공통 본문(`prefix`/`suffix`) + 1줄 변형(`variants`)만 담은 입력 파일. 허용 키만 통과하며 정답 키와 힌트를 섞지 않는다. |
| `answer-key.json` | 6세트 정답 키(`suites`)와 보류한 문제군 목록(`held`). 출처 메타(`observed`, `sources`, `synthetic`, `kind`, `ref`, `layer`)를 제거했고, `unknowns`는 `{ id, related }`만 저장해 `export --answer-key` 시 짝 기준으로 복원한다. |
| `cli.mjs` | 오프라인 검증(`check`), 목록(`list`), 내보내기(`export`), 채점(`score`) Node CLI. |
| `cli.test.mjs` | 불변식, 공개 메타 제거, 보류 분리, 오탐·미탐·보류·인용·형식 오류·`null` 오류·비ASCII/슬래시 인용·변조 차단 시험. |

## 세트 구성

| 세트 | 문항 | 묶음 | 기본 채점 대상 | 보류한 문제군 |
| --- | --- | --- | --- | --- |
| `core` | 36 | 18 | 36 | 없음 |
| `hard` | 30 | 12 | 30 | 없음 |
| `trace` | 24 | 8 | 24 | 없음 |
| `followup-qa` | 18 | 6 | 18 | 없음 |
| `handoff-qa` | 24 | 8 | 18 | `H01`, `H07` (6문항) |
| `scope-qa` | 18 | 6 | 18 | 없음 |

`handoff-qa`의 `H01`·`H07`은 실제 검토자 2명 모두 표본 범위 모호함을 지적해 원본 그대로 `held`에 두고, 기본 점수에서 6문항 전부를 분리한다.

## 사용법

```sh
P=tools/skill-eval-loop/review/verdict-eval
node "$P/cli.mjs" check
node "$P/cli.mjs" list
node "$P/cli.mjs" export scope-qa > packets.json
node "$P/cli.mjs" export handoff-qa --active-only > active-packets.json
node "$P/cli.mjs" export scope-qa --answer-key > answer-key.json
node "$P/cli.mjs" score scope-qa results.jsonl
node "$P/cli.mjs" score handoff-qa results.jsonl --held-only
node --test "$P/cli.test.mjs"
```

- 응답 JSONL의 정상 행은 `arm`, `id`, `verdict`(`FAIL`/`PASS`/`UNKNOWN`), `evidence`(빈 문자열이 없는 하나 이상의 인용 위치), `reason`을 갖는다. 실패 행은 `arm`, `id`, `error`(비어 있지 않은 값)를 쓴다. `error`가 `null`·`false`·`""`이면 정상 행으로 검증한다.
- 근거 검토를 마친 뒤에는 `reason_ok` 불리언을 추가하고 다시 `score`를 실행한다.
- 출력에는 검출(`TP`), 미탐(`FN`), 정상(`TN`), 오탐(`FP`), 보류/부재(`abstained_*`, `correct_unknown`, `unwarranted_*`, `missing`, `error`, `format`), 근거 인용(`valid_references`, `cites_decisive_line`, `invalid_references`), 묶음 지표(`correct_groups`, `verified_groups`, `verified_by_set`), 두 조건 차이(`paired_verdicts`, `paired_verified`, `paired_sets`)가 나온다.

## 독립 평가 주의

- 문항과 조건(`baseline`/`improved`) 조합마다 새 세션을 열고, 실행 순서를 섞는다.
- 모델에 전달할 때는 `export <suite>` 결과의 한 조건, 빈 줄 하나, 한 문항의 `diff`만 넣는다.
- 저장소 밖에서 도구 없이 실행해 `answer-key.json`과 인접 문항을 볼 수 없게 분리한다.
- 두 조건(`baseline`, `improved`)에는 같은 모델과 같은 추론 강도를 쓴다.
- `cases.json`의 조건문을 고치면 `answer-key.json`의 정답과 채점 기준도 함께 다시 판정한다.

## 제약 및 한계

- 이 도구는 로컬 파일만 읽는다. 모델 실행·네트워크·유료 호출·CI 연결은 없다.
- 출처 메타(`observed`, `sources`, `synthetic`, `kind`, `ref`, `layer`), 내부 이슈·커밋 SHA, 로컬 로그 경로, 환경·제품 식별자를 제거하고 `F05`·`F06`·`T03`·`Q12`와 `N13`·`Q11`의 집계 등은 합성값으로 바꿨다.
- `followup-qa`·`handoff-qa`·`scope-qa`의 `UNKNOWN` 변형 줄 다수에 `미기록`·`미수집` 같은 표현이 들어 있어 단순 키워드만으로 판정이 가능하다. 이 세 세트의 `UNKNOWN` 점수는 추론 능력의 단독 근거로 쓰지 않는다. 새 문항은 `trace`처럼 다른 대상이나 시점의 값을 주는 방식으로 작성한다.
- `handoff-qa` `H01`·`H07`의 전체 포함 채점은 `--include-held`로 명시 실행할 때만 수행한다.
