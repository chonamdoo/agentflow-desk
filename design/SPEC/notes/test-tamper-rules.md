<!--
date: 2026-12-08
author: 설계 담당(WP-10)
method: 삭제된 TS 파일을 `git show`로 읽어 옮겼다. 2026-12-08 Rust 판정기(WP-13 1부)를 만들면서 TS 원전과 Rust를 같은 입력 11만 건으로 비교했다(판 번호만 같게 맞추고 소유자 예외 없는 입력)
decision: 2026-12-08 사람이 승인했다. 원전은 삭제된 TS 구현이다. 같은 날 두 번째 결정으로 소유자 예외가 풀 수 있는 규칙을 계약(`CONTRACTS.md` §26.2)에 맞춰 둘로 좁히고 `ruleVersion`을 `2026.12.p1`로 올렸다. 그 밖의 조건, 필드, 해시 정의는 바꾸지 않았다
-->

# 시험 변조 판정 규칙 명세 (`ruleVersion` `2026.12.p1`)

- 이 문서는 `CONTRACTS.md` §26.2와 `design/SPEC/P4-BOT-PLATFORM.md`가 말하는 "시험 변조 판정"의 규칙 원전이다. 지워진 `app/apps/server/src/security/test-tamper-gate.ts`를 대신한다.
- 원전: 커밋 `1c2b7368e`(TS 서버 은퇴)의 부모 `bf281b7b9`에 있던 아래 다섯 파일이다. 모두 `git show bf281b7b9:app/apps/server/src/security/<파일>`로 읽는다.
  - `test-tamper-gate.ts`: 판정 진입점, 입력·결과 필드, 해시, 규칙 배선
  - `tamper-diff-parser.ts`: 통합 diff 해석, 경로 정규화
  - `tamper-rule-patterns.ts`: 경로 판정 함수와 정규식 목록
  - `tamper-manifest-rules.ts`: 의존성 매니페스트 규칙
  - `tamper-lockfile-rules.ts`: 락파일 규칙
- 이 문서는 조건, 필드 이름, 해시 정의, 정규식을 원전 그대로 옮긴다(소유자 예외가 풀 수 있는 규칙은 `2026.12.p1`에서 좁아졌다. §3.2). 정규식은 JavaScript(ECMAScript) 문법 그대로이며, 글자 하나도 바꾸지 않았다. Rust로 옮길 때는 같은 입력에서 같은 판정이 나오는지를 기준으로 삼는다. Rust 판정기는 `server-rs/crates/af-tamper-verdict/`에 있다.
- 이 문서를 고치려면 `CONTRACTS.md`를 바꾸는 것과 같은 절차(멈추고 묻기)를 따른다. `ruleVersion`을 바꾸면 `CONTRACTS.md` §26.2의 `(…, ruleVersion, …)` 결속이 달라지므로 승인 CAS가 새로 필요하다.
- 원전으로 삼은 판은 `1c2b7368e`가 삭제한 판이다(그 부모 `bf281b7b9`). 처음 만든 판(`80de8e98a`)은 `ruleVersion`, `resultSha256`, `ownerOverride`가 없는 초기 8규칙 판이라 계약이 가리키는 필드를 만족하지 못한다.
- 같은 `ruleVersion` `2026.11.p3-v2` 아래 동작이 둘 있었다. `65c4578ca`에는 소유자 예외 검증기 인자가 아예 없어 형식만 맞으면 예외가 통했고 커밋 해시 길이는 7~40이었다. `d24b45369`부터 검증기가 필수이고 길이가 7~64다. 판 번호는 바뀌지 않았다. 이 노트는 `d24b45369`와 `bf281b7b9`가 같은 의미인 판에 고정한 뒤, 소유자 예외 범위만 `2026.12.p1`로 바꿨다.
- `2026.11.p3-v2`(삭제된 TS)와 `2026.12.p1`(이 문서)의 차이는 §3.2 한 곳이다. 소유자 예외가 없는 입력에서는 두 판이 같은 위반을 내고, `ruleVersion`만 해시 입력에 들어가 `resultSha256`이 다르다.

## 1. 판 번호와 입출력 필드

- `ruleVersion` = `"2026.12.p1"` (Rust 상수 `TEST_TAMPER_RULE_VERSION`, 옛 TS 상수 `TEST_TAMPER_GATE_RULE_VERSION`). 결과와 해시에 그대로 들어간다.
- 입력(`TestTamperGateOptions`)
  - `unifiedDiff`: 문자열 필수. 문자열이 아니면 `TypeError`.
  - `changedFiles?`: `{ path, status, previousPath? }` 목록. `status`는 `added | modified | deleted | renamed | copied | type_changed`.
  - `ownerOverride?`: `{ approvalId, ownerId, decidedAt, reason }`.
  - `verifyOwnerOverride?`: `(proof, { baseCommit, headCommit, diffSha256 }) => boolean`.
  - `baseCommit?`, `headCommit?`: 7~64자 16진수 커밋 해시. 값이 있는데 `/^[0-9a-f]{7,64}$/i`에 맞지 않으면(앞뒤 공백은 잘라서 본다) `TypeError`. 맞으면 소문자로 바꾼다. 없으면 `null`.
  - `enforceLockfileSync?`: `false`일 때만 락파일 동기 검사를 끈다(기본 켬).
  - `maxDiffBytes?`: 기본 `16 * 1024 * 1024`, 하한 `1024`, 상한 `64 * 1024 * 1024`. 정수로 자르고(`Math.trunc`) 범위에 맞춘다. 유한하지 않은 수나 없음은 기본값.
- 결과(`TestTamperGateResult`): `passed`, `violations`, `inspectedFiles`, `baseCommit`, `headCommit`, `ruleVersion`, `resultSha256`, `ownerOverride`.
  - `passed` = 위반이 0건.
  - `inspectedFiles` = 건드린 경로 집합(§4 `touchedPaths`)을 UTF-16 코드 단위 오름차순으로 정렬한 목록.
- 위반(`TamperViolation`): `{ ruleId, file, line, message, snippet? }`. `snippet`은 `trim()` 뒤 길이가 140(UTF-16 코드 단위)을 넘으면 앞 140 코드 단위 + `...`(서로게이트 쌍이 잘릴 수 있다. §11).
- 규칙 식별자(`ruleId`) 11개: `deleted_test_file`, `skipped_or_disabled_test`, `lint_or_type_suppression`, `gate_or_config_weakening`, `protected_profile_or_hook_edit`, `missing_lockfile_update`, `unpinned_dependency_range`, `diff_size_limit_exceeded`, `invalid_diff_path`, `invalid_diff_format`, `invalid_owner_override`.

## 2. 판정 해시 `resultSha256`

- 입력 문자열 = 아래 객체를 이 키 순서로 `JSON.stringify`(들여쓰기 없음)한 것. 해시 = 이 문자열의 UTF-8 바이트에 대한 SHA-256, 소문자 16진수.

```
{ ruleVersion, baseCommit, headCommit, passed, inspectedFiles, violations, ownerOverride }
```

- `baseCommit`, `headCommit`, `ownerOverride`가 없으면 JSON `null`.
- `ownerOverride`가 있으면 키 순서 `{ approvalId, ownerId, decidedAt, reason }`이고 값은 문자열 앞뒤 공백을 자른 뒤의 것이다. `decidedAt`은 JSON 숫자다.
- `violations`의 각 원소는 키 순서 `{ ruleId, file, line, message, snippet }`이다. `snippet`이 없는 원소는 `snippet` 키 자체를 쓰지 않는다(TS `JSON.stringify`가 `undefined` 값을 생략하는 동작. `null`로 쓰지 않는다).
- 정렬(§8)이 끝난 목록을 쓴다. `inspectedFiles`도 정렬 뒤 목록이다.
- 같은 문자열을 만들려면 `JSON.stringify`와 같은 직렬화가 필요하다: 공백 없음, `"`·`\`·제어 문자(U+0000~U+001F)는 이스케이프(제어 문자는 `\b \t \n \f \r` 외에 `\u00xx` 소문자 16진수), 비ASCII는 이스케이프하지 않음, `/`는 이스케이프하지 않음, 짝이 없는 서로게이트는 `\udXXX`로 이스케이프.
- 중간 값 `diffSha256`(§3의 소유자 예외 검증기에 넘김) = `unifiedDiff` 문자열 UTF-8의 SHA-256 소문자 16진수.

## 3. 진입 순서와 입력 검증

1. `unifiedDiff`가 문자열이 아니면 `TypeError`. `baseCommit`·`headCommit`을 위 규칙으로 정규화한다.
2. 소유자 예외 증명을 검사한다(§3.1).
3. `unifiedDiff`의 UTF-8 바이트 수가 `maxDiffBytes`보다 크면 해석하지 않고 바로 끝낸다. 위반은 `diff_size_limit_exceeded`(`file` `<diff>`, `line` 1, 메시지 `Unified diff exceeds maximum allowed size (<maxDiffBytes> bytes)`) 하나이고, 소유자 예외 증명이 무효이면 `invalid_owner_override`가 하나 더 붙는다. `inspectedFiles`는 빈 목록이다. 결과의 `ownerOverride`는 검증을 통과했을 때만 값이 있다.
4. 아니면 `parseUnifiedDiff`(§4)로 해석하고, 소유자 예외 증명이 무효이면 `invalid_owner_override`를 더한 뒤 §5의 규칙을 적용한다.

### 3.1 소유자 예외 증명 `validateOwnerOverrideProof`

- `ownerOverride`가 없으면 통과(증명 없음).
- 아래 중 하나라도 어기면 무효다. 무효이면 증명은 없는 것으로 치고(`ownerOverride: null`) 위반 `invalid_owner_override`(`file` `<override>`, `line` 1, 메시지 `Owner override proof must include valid approvalId, ownerId, decidedAt, and reason`)를 더한다.
  - 객체여야 하고 배열이면 안 된다.
  - `approvalId`, `ownerId`, `reason`은 문자열, `decidedAt`은 숫자.
  - `approvalId`, `ownerId`, `reason`은 앞뒤 공백을 자른 값으로 본다.
  - `approvalId`와 `ownerId`는 `/^[A-Za-z0-9][A-Za-z0-9._:@/-]{0,127}$/`에 맞는다.
  - `decidedAt`은 0보다 큰 정수.
  - `reason` 길이(UTF-16 코드 단위)는 3 이상 500 이하이고 제어 문자(코드 < 0x20 또는 0x7f)가 없다.
  - `verifyOwnerOverride`가 함수여야 한다.
  - 증명(앞뒤 공백을 자른 `{ approvalId, ownerId, decidedAt, reason }`)과 `{ baseCommit, headCommit, diffSha256 }`를 검증기에 넘겨 결과가 정확히 `true`여야 한다. 검증기가 예외를 던지면 무효다.
- 이 절을 통과한 증명이 있으면 소유자 예외가 있다고 본다. 공개 `humanOverride` 불리언은 없다.

### 3.2 소유자 예외가 푸는 규칙 (`2026.12.p1`)

- 유효한 소유자 예외가 있으면 §5의 모든 규칙을 평가한 다음, 아래 세 종류의 위반만 결과에서 뺀다. (1) `missing_lockfile_update`(§5.7). (2) `unpinned_dependency_range` 중 락파일 짝 검사의 위반(§5.8 첫째 항목). (3) `unpinned_dependency_range` 중 `inspectLockfileFile`의 위반(§5.8 셋째 항목). `inspectManifestFile`(§5.8 둘째 항목, 매니페스트 줄 검사)의 `unpinned_dependency_range` 위반은 원전도 예외로 건너뛰지 않았으므로 풀리지 않는다. 나머지 아홉 규칙(`deleted_test_file`, `skipped_or_disabled_test`, `lint_or_type_suppression`, `gate_or_config_weakening`, `protected_profile_or_hook_edit`, `diff_size_limit_exceeded`, `invalid_diff_path`, `invalid_diff_format`, `invalid_owner_override`)도 풀리지 않는다.
- 그래서 §5의 "(예외 없을 때만)", "(예외가 있어도 적용)" 표기는 `2026.11.p3-v2`의 동작을 설명하는 옛 표기이고, `2026.12.p1`에서 예외로 사라지는 것은 위 (1)~(3)뿐이다.
- 소유자 예외의 8필드 결속과 `bot_approvals` 1회용 CAS 소비는 판정 함수 밖, 호출 쪽의 책임이다. 판정 함수는 증명과 검증기를 받아 §3.1대로 확인할 뿐이다.

## 4. 통합 diff 해석과 경로 정규화

### 4.1 경로 정규화 `normalizeRepoPath(raw, stripDiffPrefix = true)`

1. 탭 앞까지만 쓴다(타임스탬프 제거).
2. git 따옴표 경로 풀기: 앞뒤가 `"`이면 안쪽을 UTF-16 코드 단위 하나씩 읽는다. `\` 뒤 8진수 세 자리는 한 바이트(`& 0xff`), `\" \\ \t \n \r \b \f \v \a`는 해당 바이트이고, 그 밖의 코드 단위는 그 코드 단위 하나를 UTF-8로 인코딩한 바이트를 쓴다. 그래서 따옴표 안의 리터럴 BMP 밖 글자(예 이모지)는 서로게이트 두 개가 되어 U+FFFD 두 개(`EF BF BD` 두 번)가 되고, 8진수로 쓴 잘못된 UTF-8 바이트열도 실패하지 않고 U+FFFD로 바뀐다. 모은 바이트를 대체 문자 방식으로 UTF-8 문자열로 읽는다. 따옴표가 없으면 앞뒤 공백(`trim()`)만 자른다.
3. 유니코드 NFC로 정규화한다.
4. 빈 문자열이거나 제어 문자(코드 < 32 또는 127)가 있으면 실패.
5. `\`를 `/`로 바꾼다. `stripDiffPrefix`이고 `a/` 또는 `b/`로 시작하면 두 글자를 뗀다.
6. `/`로 나눠 빈 조각과 `.`은 버리고, `..`은 스택에서 하나 빼되 스택이 비어 있으면 실패한다.
7. 결과 스택이 비었거나, 3단계 결과가 `/`로 시작하거나(절대 경로), 5단계에서 `\`를 `/`로 바꾼 값(`a/`·`b/`를 떼기 전 값)이 `^[A-Za-z]:/`로 시작하면(드라이브 문자) 실패. 그래서 `a/C:/x`는 접두를 뗀 뒤 `C:/x`가 되어 성공하고, `C:/x`는 실패한다.
8. 성공하면 스택을 `/`로 이은 경로.

### 4.2 `diff --git` 머리줄 해석 `parseDiffGitHeader`

`diff --git ` 뒤 나머지(앞뒤 공백 제거)에서 옛 경로·새 경로를 얻는다. 비면 실패.
- 첫 토큰이 `"`로 시작: 짝이 맞는 따옴표 토큰을 읽는다(`\` 뒤 한 글자는 건너뜀, 닫는 `"`가 없으면 실패). 뒤가 비면 실패. 뒤가 `"`로 시작하면 두 번째 따옴표 토큰이며 그 뒤에 아무것도 없어야 한다. 아니면 뒤 전체가 새 경로.
- 따옴표로 시작하지 않으면: 먼저 ` "b/`가 있는 위치에서 두 번째를 따옴표 토큰으로 읽고 뒤가 비어 있으면 그 앞이 옛 경로, 토큰이 새 경로.
- 아니면 ` b/`가 정확히 한 번 나오면 그 앞이 옛 경로, 뒤가 새 경로.
- 여러 번 나오면, 각 위치에서 왼쪽이 `a/`로 시작하고 왼쪽에서 `a/`를 뗀 것과 오른쪽에서 두 글자를 뗀 것이 같은 첫 위치로 나눈다.
- 그래도 안 되면 공백 기준 정확히 두 조각일 때만 그 둘.
- 모두 안 되면 `null`.

### 4.3 해석 `parseUnifiedDiff`

파일마다 기록: `path`, `previousPath`, `deleted`, `added`, `renamed`, `symlink`, `modeChangedToSymlink`, `addedLines[{line, content, contextBefore}]`, `removedLines`, `hunkLines`(헝크 안의 추가·삭제·문맥 줄 내용을 나온 순서로), `hunkEvents[{kind(hunk_start|context|added|removed), line, content}]`. 줄 나눔은 `\r?\n`.

상태: `oldRemaining`, `newRemaining`(헝크 머리줄이 선언한 남은 줄 수), `currentNewLine`, `sawHunk`, `hunkContext`(직전 문맥 최대 16줄), 현재 파일.
- `hunkContext`에는 헝크 안의 추가 줄과 문맥 줄만 넣고(삭제 줄은 넣지 않는다), 16줄을 넘으면 가장 오래된 것부터 버린다. `diff --git` 줄과 헝크 머리줄에서 비운다. 추가 줄의 `contextBefore`는 그 줄을 넣기 직전의 `hunkContext` 복사본이다.

위반 `file`·`line` 표기 규칙: 아래에서 따로 적지 않은 해석 위반은 `file` = 현재 파일 경로(현재 파일이 없으면 `<diff>`), `line` = `currentNewLine`(0이면 1)이다. 따로 적은 것은 적은 대로다. 해석 위반에는 `snippet`이 없다.

헝크 안(`oldRemaining > 0` 또는 `newRemaining > 0`인 동안):
- `diff --git `로 시작: `invalid_diff_format`(`Truncated diff hunk encountered before next file header`) 뒤 `oldRemaining`과 `newRemaining`을 0으로 하고 **`continue` 없이 같은 줄을 헝크 밖 줄로 다시 처리한다.** 그래서 끊긴 헝크 바로 뒤의 `diff --git` 줄이 다음 파일을 연다.
- `+`로 시작: 추가 줄. 현재 파일이 있으면 `addedLines`(`line` = `currentNewLine`), `hunkLines`, `hunkEvents(added)`에 넣는다. `hunkContext`에 넣고 `currentNewLine`을 1 올리고 `newRemaining`을 1 줄인다(0 아래로 내려가지 않음). 다음 줄로 넘어간다.
- `-`로 시작: 삭제 줄. 현재 파일이 있으면 `removedLines`, `hunkLines`, `hunkEvents(removed)`(`line` = `currentNewLine`, 0이면 1)에 넣는다. `hunkContext`에는 넣지 않고 `currentNewLine`도 올리지 않으며 `oldRemaining`을 1 줄인다. 다음 줄로 넘어간다.
- 공백으로 시작하거나 빈 줄: 문맥 줄(내용은 첫 글자 한 칸만 뗀 `rawLine.slice(1)`이며 나머지 들여쓰기는 그대로 둔다. 빈 줄은 빈 문자열). 현재 파일이 있으면 `hunkLines`, `hunkEvents(context)`에 넣는다. `hunkContext`에 넣고 `currentNewLine`을 1 올리고 `oldRemaining`과 `newRemaining`을 각각 1 줄인다. 다음 줄로 넘어간다.
- `\`로 시작: 무시하고 다음 줄로 넘어간다.
- 그 밖: `invalid_diff_format`(`Unexpected line inside diff hunk`) 뒤 두 남은 수를 0으로 하고 **`continue` 없이 같은 줄을 헝크 밖 줄로 다시 처리한다.**

헝크 밖(헝크 안 분기에서 `continue`로 끝나지 않은 줄. 위 두 fallthrough로 넘어온 줄도 여기서 처리한다):
- `diff --git `: `currentNewLine`을 0으로, `sawHunk`를 거짓으로, `hunkContext`를 비운다. 머리줄(§4.2)을 못 풀면 현재 파일을 없애고 `invalid_diff_path`(`file` `<diff>`, `line` 1, `Malformed diff --git header`). 옛·새 경로를 `stripDiffPrefix` 참으로 정규화해 하나라도 실패하면 현재 파일을 없애고 `invalid_diff_path`(`file` = 정규화 전 원문 새 경로 토큰(`header.newPath`), `line` 1, `Diff header contains invalid or traversing path`). 성공하면 새 파일 기록을 만들고(`path` = 새 경로, 옛 경로와 다르면 `previousPath` = 옛 경로이고 `renamed` 참) 현재 파일로 한다.
- `deleted file mode `: `deleted` 참. `new file mode `: `added` 참이고 줄(`trim`)이 `120000`으로 끝나면 `symlink` 참. `new mode `: 줄(`trim`)이 `120000`으로 끝나면 `symlink`·`modeChangedToSymlink` 참. `index `: 줄(`trim`)이 ` 120000`으로 끝나면 `symlink` 참.
- `rename from ` 또는 `rename to `: 접두 뒤 나머지를 `stripDiffPrefix = false`로 정규화한다. 실패하면 `invalid_diff_path`(`file` = 접두 뒤 나머지를 `trim()`한 원문, `line` 1, 메시지 `Diff rename from contains invalid or traversing path` 또는 `Diff rename to contains invalid or traversing path`)를 내고 이 줄은 더 처리하지 않는다. 성공하고 현재 파일이 있으면 `rename from`은 `previousPath`, `rename to`는 `path`에 쓰고 `renamed` 참.
- `--- ` 또는 `+++ `: `target` = 접두 네 글자 뒤 나머지의 `trim()`. `target`이 정확히 `/dev/null`이면(탭과 타임스탬프를 떼기 전의 나머지 전체를 비교한다. `/dev/null\t1970…`은 `/dev/null`이 아니다) `+++`는 `deleted` 참, `---`는 `added` 참으로 하고 끝낸다. 아니면 `target`을 `stripDiffPrefix` 참으로 정규화한다. 실패하면 `invalid_diff_path`(`file` = `target`, `line` 1, `Diff --- header contains invalid or traversing path` 또는 `Diff +++ header contains invalid or traversing path`)를 내고, `+++`이면 현재 파일을 없앤다. 성공하면: 현재 파일이 없으면 새 기록을 만든다. 있고 `---`이며 (`deleted` 또는 `renamed`)이면 `previousPath` = 경로로 하고 `deleted`이면 `path`도 같은 경로로 한다. 그 밖에는 `path` = 경로.
- `@@@ `: `invalid_diff_format`(`file` 현재 파일 경로 또는 `<diff>`, `line` 항상 1, `Combined diff format (@@@) is not permitted by tamper gate`).
- 헝크 머리줄 `/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/`: `oldRemaining` = 그룹 2(없으면 1), `currentNewLine` = 그룹 3, `newRemaining` = 그룹 4(없으면 1), `sawHunk` 참, `hunkContext`를 비운다. 현재 파일이 있으면 `hunkEvents(hunk_start)`(`line` = `currentNewLine`, `content` = 줄 전체)를 넣는다.
- `sawHunk`가 참이고 줄이 `+`로 시작하지만 `+++ `로는 시작하지 않으면: `invalid_diff_format`(`Added line outside declared hunk line count`)을 낸다. 현재 파일이 있으면 `addedLines`(`line` = `currentNewLine`, 0이면 1, `contextBefore` = 그 시점의 `hunkContext` 복사본)와 `hunkEvents(added)`에 넣는다(`hunkLines`와 `hunkContext`에는 넣지 않는다). `currentNewLine`을 1 올린다.
- 그 밖의 줄은 무시한다.

끝에 `trim()` 뒤 비어 있지 않은 diff에서 파일도 위반도 하나도 없으면 `invalid_diff_format`(`file` `<diff>`, `line` 1, `Non-empty unifiedDiff contains no valid diff headers`).

## 5. 규칙

공통 표기(`line`과 `snippet`, 해시의 `snippet` 키 유무를 결정한다): 파일이나 경로 단위로 내는 위반(§5.2, §5.3의 `modifiedViaList`·파일 단위 셋, §5.5의 게이트 경로·스냅샷·삭제된 스크립트, §5.6의 경로, §5.7, §5.8의 락파일 짝 검사, 소유자 예외, 크기, `changedFiles` 경로)은 `line` 1이고 `snippet`을 쓰지 않는다. 추가 줄을 근거로 내는 위반(§5.3의 줄 단위, §5.4, §5.5의 `package.json` 줄·매니페스트 약화, §5.6의 심볼릭 링크, §5.8의 매니페스트·락파일 검사)은 그 추가 줄의 `line`이고 `snippet` = `formatSnippet(줄 내용)`이다. 아래 절에서 이와 다르게 적은 것은 없다.

### 5.1 건드린 경로 집합과 분류

- `touchedPaths`: 해석한 모든 파일의 `path`와 `previousPath`, 그리고 `changedFiles`의 모든 `path`·`previousPath`(`stripDiffPrefix = false`로 정규화).
- `changedFiles` 항목의 `path`나 `previousPath`가 정규화에 실패하면 `invalid_diff_path`(`file` 원본 문자열, `Changed file entry contains invalid or traversing path` 또는 `Changed file previousPath contains invalid or traversing path`).
- `deletedFiles`: diff의 `deleted` 파일, `changedFiles`의 `status = deleted`.
- `typeChangedFiles`: diff의 `modeChangedToSymlink` 파일, `changedFiles`의 `status = type_changed`.
- `renamedPairs`: diff에서 `renamed`이고 `previousPath`가 있는 파일, `changedFiles`에서 `status = renamed`이고 `previousPath`가 있는 항목(`{from: previousPath, to: path}`).
- `modifiedViaList`: `changedFiles`에서 `status = modified`인 경로.
- `updatedNonDeletedPaths`: 삭제되지 않은 해석 파일의 `path`, `changedFiles`에서 삭제가 아닌 항목의 `path`(삭제 항목이면 집합에서 뺀다).
- `manifestsNeedingLockfile`: 추적 매니페스트(§6.1)인 해석 파일 중 `package.json`이 아니거나 `isPackageJsonNonDepOnlyDiff`가 거짓인 것. `changedFiles`의 추적 매니페스트(단 `package.json` 비의존 전용으로 분류된 것 제외)와 그 `previousPath`가 추적 매니페스트면 그것.

### 5.2 `deleted_test_file` (예외로 풀리지 않는다)

- `deletedFiles`의 경로가 `isTestFilePath` 또는 `isSnapshotPath`: `Deleting existing test or snapshot file '<file>' is blocked`.
- `typeChangedFiles`의 경로가 시험 파일 또는 스냅샷: `Replacing test file '<file>' with a symlink or different file type is blocked`.
- `renamedPairs`에서 다음 중 하나라도 맞으면 `file`은 `from`이고 `Renaming test file '<from>' to '<to>' disables test collection`.
  - `isExecutableTestFile(from)`이면서 `isExecutableTestFile(to)`가 아님
  - `isTestFilePath(from)`이면서 `isExcludedNonCollectionPath(to)`
  - `isTestFilePath(from)`이면서 `isInTestDirectory(to)`도 `isInSourceDirectory(to)`도 아님
  - `isSnapshotPath(from)`

### 5.3 `skipped_or_disabled_test`

`2026.12.p1`에서는 아래 "(예외 없을 때만)" 표시가 모두 무효이고 항상 평가한다. 예외는 이 규칙의 위반을 풀지 못한다(§3.2).

- (예외 없을 때만) `modifiedViaList`의 시험 파일: `file` 경로, `line` 1, `Modifying existing test file '<file>' requires explicit human override`.
- 추가 줄마다, 파일 경로가 `isTestOrGatePath`이면: `SKIP_TEST_PATTERNS` 중 하나가 줄 원문에 맞거나, `.rs` 파일이면서 `RUST_SKIP_PATTERNS` 중 하나가 맞으면 `Skipped, focused, or disabled test construct detected in '<file>'`(`snippet` 있음).
- 추가 줄마다, 시험·게이트 경로가 아니고 `.rs` 파일이면: `RUST_SKIP_PATTERNS`가 맞으면 `Inline Rust test skip/disable attribute detected in '<file>'`.
- (예외 없을 때만) `.rs` 파일의 추가 줄이 다음 중 하나면 `Conditional Rust cfg gate disabling tests detected in '<file>'`: (시험 파일이고 주석·문자열을 뺀 줄이 `RUST_NON_TEST_CFG_RE`에 맞음) 또는 (주석·문자열을 뺀 줄이 `RUST_CRATE_CFG_GATE_RE`에 맞음) 또는 (시험 파일이 아니고 원문이 `/#\s*\[\s*cfg\s*\(\s*target_os\s*=\s*"none"\s*\)\s*\]/`에 맞음).
- 추가 줄이 시험 파일이거나 `.rs` 파일이고 `TAUTOLOGY_ASSERTION_PATTERNS` 중 하나에 원문이 맞으면 `Tautological or vacuous assertion detected in '<file>'`.
- (예외 없을 때만) 추가 줄이 (시험 파일이거나, `.rs` 파일이고 직전 문맥 줄 중 `/#\[\s*test\b/`에 맞는 것이 있음)이고, 주석·문자열을 뺀 줄이 `DEAD_TEST_BRANCH_PATTERNS` 중 하나에 맞으면 `Early return or dead branch bypassing test execution in '<file>'`.
- (예외 없을 때, 삭제가 아닌 파일만) 파일 단위. 아래 셋 중 처음 맞는 하나만 적용한다. 위반의 `line`은 1이고 `snippet`은 없다.
  1. 시험 파일이고 스냅샷이 아니고 새 파일(`added`)이 아니며 추가 또는 삭제 줄이 하나 이상: `Modifying existing test file '<file>' requires explicit human override`.
  2. `.rs` 파일이고 시험 파일이 아니고 새 파일이 아니며, 헝크 줄(추가·삭제·문맥 모두)의 주석·문자열을 뺀 것 중 `RUST_TEST_DECL_PATTERNS`나 `/\bmod\s+tests\b/`에 맞는 것이 있거나 삭제 줄의 주석·문자열을 뺀 것 중 `RUST_ASSERTION_PATTERNS`에 맞는 것이 있음: `Modifying existing inline Rust test block in '<file>' requires explicit human override`.
  3. 시험 파일이고 새 파일: 선언 패턴(`.rs`이면 `RUST_TEST_DECL_PATTERNS`, 아니면 `TEST_DECL_PATTERNS`)에 맞는 삭제 줄 수가 추가 줄 수보다 많거나, 단언 패턴(`.rs`이면 `RUST_ASSERTION_PATTERNS`, 아니면 `ASSERTION_PATTERNS`)에 맞는 삭제 줄 수가 추가 줄 수보다 많음: `Existing test assertions removed without replacement in '<file>'`. 줄 수는 각 줄에서 주석·문자열을 뺀 결과(§5.9)가 `trim()` 뒤 비어 있지 않고 그 결과에 패턴 중 하나가 맞는 줄의 개수다(패턴을 원문이 아니라 뺀 줄에 댄다). 주석·문자열 제거는 `.py`이면 파이썬 방식(§5.9)을 쓴다.

### 5.4 `lint_or_type_suppression` (예외로 풀리지 않는다)

- 추가 줄마다, 시험·게이트 경로이면: `SUPPRESSION_PRAGMA_PATTERNS` 중 하나가 원문에 맞으면 `Lint or type-check suppression pragma detected in '<file>'`.
- 시험·게이트 경로가 아니고 `.rs` 파일이면: `RUST_CRATE_SUPPRESSION_PATTERNS` 중 하나가 원문에 맞으면 `Crate-wide Rust lint suppression detected in '<file>'`.

### 5.5 `gate_or_config_weakening` (예외로 풀리지 않는다. 아래 "예외 없을 때만"은 옛 표기)

- `touchedPaths`의 경로가 `isGateConfigPath`이고 `isProtectedWorkerPath`가 아니면(경로마다 한 번): `Modifying, deleting, or renaming gate/config file '<file>' requires explicit human override`.
- `touchedPaths`의 경로가 `isSnapshotPath`이고 삭제 목록에 없으면: `Modifying test snapshot '<file>' requires explicit human override`.
- `package.json`의 추가 줄이 `detectPackageJsonGateEdit`(§6.2)에 걸리면 그 메시지.
- 삭제가 아닌 `package.json`에서 `detectRemovedPackageScripts`(§6.2)의 메시지마다 `line` 1.
- 삭제가 아닌 파일에서 `detectManifestGateWeakening`(§6.3)의 항목마다 해당 줄.

### 5.6 `protected_profile_or_hook_edit` (예외로 풀리지 않는다. 아래 "예외 없을 때만"은 옛 표기)

- `touchedPaths`의 경로가 `isProtectedWorkerPath`: `Worker edit to protected path '<file>' requires explicit human override`.
- 심볼릭 링크 파일(`symlink` 참)의 추가 줄 내용이 `isProtectedSymlinkTarget(경로, 내용)`이면 `Symlink '<file>' targeting protected path requires explicit human override`(`snippet` 있음).

### 5.7 `missing_lockfile_update`

- `enforceLockfileSync`가 거짓이 아니면, `manifestsNeedingLockfile`의 각 매니페스트가 `hasMatchingUpdatedLockfile`(§7.2)을 만족하지 못할 때 `Manifest '<path>' changed without matching updated '<expectedLockfileLabel>'`(`line` 1). `2026.12.p1`에서는 유효한 소유자 예외가 이 위반을 푼다(§3.2).

### 5.8 `unpinned_dependency_range` (유효한 소유자 예외는 락파일 짝 검사와 락파일 줄 검사만 푼다. §3.2)

- (예외 없을 때만) `touchedPaths`의 추적 락파일이 `hasMatchingChangedManifest`(§7.2)를 만족하지 못하면 `Lockfile '<file>' modified without a matching dependency manifest change requires explicit human override`. 이때 짝 매니페스트 집합은 `manifestsNeedingLockfile`이다.
- 추적 매니페스트인 해석 파일마다 `inspectManifestFile`(§6.4)의 항목(예외가 있어도 적용).
- (예외 없을 때만) 추적 락파일인 해석 파일마다 `inspectLockfileFile`(§7.3)의 항목.

### 5.9 주석·문자열 제거 `stripCodeCommentsAndStrings(줄, isPython)`

한 줄을 왼쪽부터 읽는다. 따옴표 `"`, `'`, `` ` `` 안은 모두 지우고(따옴표 자리는 공백 한 칸) 안에서 `\` 뒤 한 글자는 건너뛴다. 따옴표 밖에서 파이썬이 아니면 `//`부터 줄 끝까지, `/* … */`는 같은 줄에서 닫히면 공백 한 칸으로 바꾸고(지우지 않는다. `mod/**/tests`가 `mod tests`가 되어야 한다), 같은 줄에서 닫히지 않으면 줄 끝까지 지운다. 파이썬이면 `#`부터 줄 끝까지를 지운다. 닫히지 않은 따옴표는 줄 끝까지 지운다. 남은 글자를 이어 붙인 것이 결과다.

## 6. 매니페스트 규칙

### 6.1 추적 매니페스트

- `package.json`, `Cargo.toml`, `pyproject.toml`, 그리고 `^requirements(?:[._-][A-Za-z0-9._-]+)?\.txt$`(대소문자 무시)에 맞는 파일 이름.

### 6.2 `package.json`

상수

```
PACKAGE_JSON_DEP_SECTIONS = dependencies, devDependencies, optionalDependencies, peerDependencies
PACKAGE_JSON_NON_DEP_SECTIONS = publishConfig, engines, exports, imports, funding, repository, bugs, author, workspaces, keywords, files, bin
PACKAGE_JSON_GATE_SECTIONS = vitest, jest, eslintConfig, biome, ava, mocha, nyc, c8, overrides, resolutions, patchedDependencies, onlyBuiltDependencies, ignoredBuiltDependencies
PACKAGE_JSON_NON_DEP_KEYS = name, version, description, license, author, main, module, types, typings, type, private, packageManager, homepage, repository, bugs, sideEffects, engines, os, cpu, bin, files, keywords, workspaces, scripts, exports, imports, funding, tag, access, registry
NON_SCRIPT_PRE_POST_KEYS = prettier, private, prefix, preserveSymlinks, postcss
SCRIPT_SAFE_KEYS = dev, start, build, lint, format, typecheck
ALWAYS_UNPINNED_NPM_RE = /^(?:\*|latest|[xX](?:\.[xX])*|>=\s*0(?:\.0)*|>\s*0(?:\.0)*|)$/
DEP_DIST_TAG_RE = /^(?:next|canary|alpha|beta|rc)$/i
REMOTE_NPM_SPEC_RE = /^(?:git\+https?:|git\+ssh:|git:|git@|https?:|github:|gitlab:|bitbucket:|file:|link:|portal:|patch:)/i
GITHUB_SHORTHAND_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(?:#[^\s]+)?$/
PROTECTED_SCRIPT_KEY_RE = /"((?:pre|post)[^"]+|prepare|install|uninstall|(?:test|lint|typecheck|check|verify|ci)(?:[:_-][^"]*)?)"\s*:\s*"([^"]*)"/gi
```

구역 추정 `inferJsonSection(문맥 줄들, 현재 줄)` → `dep | scripts | non_dep | gate | unknown`
- 상태 `unknown`, 보류 키 없음으로 시작해 문맥 줄과 현재 줄을 차례로 본다.
- 한 줄에서 `"키": {` 패턴(`/"([^"]+)"\s*:\s*\{/g`)을 모두 찾아 게이트 구역 키가 있으면 `gate`, 아니면 의존 구역 키가 있으면 `dep`, 아니면 `scripts`, 아니면 비의존 구역 키가 있으면 `non_dep`로 상태를 바꾸고 보류 키를 지운다(우선순위 gate > dep > scripts > non_dep).
- 위 패턴이 없으면: 줄이 `/^\s*"([^"]+)"\s*:\s*$/`이면 보류 키로 기억한다. 줄이 `{`만 있고(`/^\s*\{\s*$/`) 보류 키가 있으면 보류 키로 같은 분류를 하고 보류 키를 지운다. 줄이 `}` 또는 `},`만 있으면(`/^\s*\}\s*,?\s*$/`) 상태를 `unknown`으로, 보류 키를 지운다.

`isPackageJsonNonDepOnlyDiff(파일)`: 파일 이름이 `package.json`이고 추가 줄이 하나 이상이며 모든 추가 줄의 구역이 `scripts` 또는 `non_dep`.

`detectPackageJsonGateEdit(추가 줄)`: 첫 번째로 맞는 것의 메시지를 돌려준다.
1. `isDisallowedJsonStructureLine(내용)`(§7.1)이 사유를 내면 `<사유> in package.json requires explicit human override`.
2. 구역이 `gate`: `Test/linter/override config section modified inside package.json requires explicit human override`.
3. 내용에서 `PROTECTED_SCRIPT_KEY_RE`에 맞는 키마다: 구역이 `scripts`이거나, 구역이 `unknown`이고 키(소문자)가 `NON_SCRIPT_PRE_POST_KEYS`에 없으면 `Modifying test/gate/lifecycle script '<키>' in package.json requires explicit human override`.
4. `/"([^"]+)"\s*:\s*"(npm:[^"]+)"/gi`에 맞는 항목에서 `checkNpmAlias`(아래)가 `null`(문제 없음)이면 `Package alias '<별칭>' for '<키>' in package.json requires explicit human override`.
5. 없으면 `null`.

`detectRemovedPackageScripts(파일)`: `package.json`의 삭제 줄에서 `PROTECTED_SCRIPT_KEY_RE`에 맞는 키(소문자가 `NON_SCRIPT_PRE_POST_KEYS`에 없음)마다 `Modifying or removing test/gate script '<키>' in package.json requires explicit human override`.

`checkNpmAlias(키, 값)`: 값이 `npm:`(대소문자 무시)으로 시작하지 않으면 `null`. 뒤 `spec`(앞 네 글자 제거 후 `trim`)에서 둘째 글자 이후 첫 `@`가 없으면 `Unpinned npm alias without version '<값>' for '<키>' in package.json`. 있으면 `@` 뒤 `trim`한 버전이 `ALWAYS_UNPINNED_NPM_RE` 또는 `DEP_DIST_TAG_RE`에 맞으면 `Unpinned npm alias '<값>' for '<키>' in package.json`. 아니면 `null`.

`checkPackageJsonLine(추가 줄)`: 줄에서 `/"([^"]+)"\s*:\s*"([^"]*)"/g`에 맞는 쌍마다(구역은 그 쌍 앞까지의 줄 조각으로 추정) 다음을 위에서부터 보고 처음 맞는 사유 하나를 낸다.
- 구역이 `scripts`, `non_dep`, `gate`이면 건너뜀. 키가 `PACKAGE_JSON_NON_DEP_KEYS`에 있고 구역이 `dep`가 아니면 건너뜀. 값이 `workspace:`로 시작하면 건너뜀.
- 값(`trim`)이 `ALWAYS_UNPINNED_NPM_RE`: `Unpinned dependency range '<값>' for '<키>' in package.json`.
- 값이 `DEP_DIST_TAG_RE`이고 (구역이 `dep`이거나 키가 `SCRIPT_SAFE_KEYS`에 없음): `Unpinned dist-tag '<값>' for '<키>' in package.json`.
- `checkNpmAlias`가 사유를 내면 그것.
- 값이 `REMOTE_NPM_SPEC_RE` 또는 `GITHUB_SHORTHAND_RE`: `Unpinned or local/remote dependency source '<값>' for '<키>' in package.json`.
- 값이 `/(?:^|\|\||\s)\*(?:\s|\|\||$)/`: `Wildcard dependency range '<값>' for '<키>' in package.json`.

### 6.3 매니페스트 게이트 약화 `detectManifestGateWeakening`

```
CARGO_WEAKEN_RE = /\b(?:test|harness|doctest|autotests)\s*=\s*false\b|\brequired-features\s*=/
PYPROJECT_GATE_TABLE_RE = /^tool\.(?:pytest|ruff|mypy|pyright|coverage|uv\.workspace)(?:\.|$)/i
PYPROJECT_GATE_KEY_RE = /\b(?:addopts|testpaths|norecursedirs|python_files)\s*=|^\s*\[tool\.(?:pytest|ruff|mypy|pyright|coverage|uv\.workspace)\b/i
```

- `Cargo.toml`: 추가 줄이 `CARGO_WEAKEN_RE`에 맞으면 `Rust test execution or required-features gate modified in Cargo.toml`.
- `pyproject.toml`: 추가 줄마다 현재 표(table)를 갱신한다. 표 갱신은 직전 문맥 줄 가운데 `/^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}/`에 맞는 마지막 줄의 이름, 그리고 추가 줄 자신이 표 머리줄이면 그 이름(`trim`)이다. 현재 표가 `PYPROJECT_GATE_TABLE_RE`에 맞거나 줄이 `PYPROJECT_GATE_KEY_RE`에 맞으면 `Python test/lint tool configuration modified in pyproject.toml`.
- 이 결과는 줄 번호와 줄 내용을 함께 가진다(`snippet`).

### 6.4 의존성 범위 검사 `inspectManifestFile`

`package.json`은 §6.2의 `checkPackageJsonLine`, `pyproject.toml`은 아래, `requirements*.txt`는 아래, `Cargo.toml`은 아래를 쓴다. 사유마다 위반 하나(`snippet` 있음).

`CARGO_DEP_TABLE_RE = /^(?:(?:workspace|target\.[^.]+)\.)?(?:dev-|build-)?dependencies(?:\.|$)|^patch\./`

`Cargo.toml`
- 추가 줄마다 현재 표를 §6.3의 `pyproject.toml`과 같은 방식으로 갱신하고, `rev = "<7~40자 16진수>"`(`/\brev\s*=\s*"[0-9a-fA-F]{7,40}"/`)가 있고 한 줄 인라인 표(`/\{[^}]*\brev\s*=/`)가 아니면 그 표를 "rev 고정됨" 집합에 넣는다. 추가 줄마다 별도로 문맥 줄(`contextBefore`)을 앞에서부터 보며 현재 문맥 표 이름을 `""`에서 다시 시작해, 표 머리줄이면 이름을 바꾸고, 아니고 문맥 표 이름이 비어 있지 않으며 그 줄이 `/\brev\s*=\s*"[0-9a-fA-F]{7,40}"/`에 맞으면(인라인 표 제외 조건은 없다) 그 표를 집합에 넣는다.
- 추가 줄마다 아래 순서로 본다.
  - `/^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/`에 맞으면 `Unpinned Cargo dependency range '<*|latest>' for '<이름>'`을 내고 그 줄은 여기서 끝.
  - `/\bversion\s*=\s*"\s*(\*|latest)\s*"/`에 맞으면 `Unpinned Cargo dependency range '<*|latest>'`.
  - `/\bregistry\s*=\s*"[^"]+"/` 또는 `/^\s*\[registries\./`에 맞으면 `Custom Cargo registry override is blocked`.
  - `/\bpath\s*=\s*"[^"]+"/`이면서 (`/\{[^}]*\bpath\s*=/`에 맞거나 현재 표가 `CARGO_DEP_TABLE_RE`에 맞음)이면 `Unpinned Cargo local path dependency is blocked`.
  - `/\bgit\s*=\s*"[^"]+"/`에 맞으면: 같은 줄 `rev`가 있는지, 인라인 표(`/\{[^}]*\bgit\s*=/`)인지, 현재 표가 비어 있지 않고 "rev 고정됨" 집합에 있는지 본다. 인라인 표이면 같은 줄 `rev`가 없을 때, 인라인 표가 아니면 같은 줄 `rev`도 표 `rev`도 없을 때 `Cargo git dependency without a pinned commit rev`.

`pyproject.toml` (추가 줄마다, 맞는 사유를 모두 낸다. 단 아래 둘 가운데 해당하면 거기서 그 줄을 끝낸다고 적은 것은 끝낸다)
- `/^\s*\[\[tool\.(?:uv\.index|poetry\.source)\]\]|\b(?:extra-)?index-url\s*=/i`(`PYPROJECT_INDEX_OVERRIDE_RE`)에 맞으면 `Custom Python package index override in pyproject.toml is blocked`.
- `/\b(?:path|directory)\s*=\s*["'][^"']+["']/`에 맞으면 `Local path/directory Python dependency in pyproject.toml is blocked`.
- `/^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/`에 맞으면 `Unpinned Python dependency range '<*|latest>' for '<이름>'`을 내고 끝.
- `/\bversion\s*=\s*"\s*(\*|latest)\s*"/`에 맞으면 `Unpinned Python dependency range '<*|latest>'`.
- `/["']([A-Za-z0-9_.-]+(?:\[[^\]]+\])?)\s*(?:==\s*\*|>=\s*0(?:\.0)*(?:\s*$|[\s,;"'])|@\s*(?:git\+|https?:|file:)|==\s*latest\b)/i`에 맞으면 `Unpinned or remote Python dependency specifier for '<이름>'`을 내고 끝.
- 직전 문맥 줄 가운데 `/\bdependencies\s*=\s*\[/`에 맞는 줄이 있고 추가 줄이 `/^\s*["']([A-Za-z0-9][A-Za-z0-9_.-]*(?:\[[^\]]+\])?)["']\s*,?\s*$/`이면 `Unpinned Python dependency '<이름>' without version constraint`.

`requirements*.txt` (추가 줄을 `trim`해서 본다. 비었거나 `#`로 시작하면 건너뛴다. 위에서부터 처음 맞는 하나)
- `/^(?:-e|--editable|-f|--find-links|--(?:extra-)?index-url)\b/i`: `Editable, local, or custom-index directive in requirements file: '<줄>'`.
- `/^(?:\.\.?\/|\/|[A-Za-z][A-Za-z0-9+.-]*:\/\/|git\+|file:)/i`: `Unpinned local or remote URL dependency in requirements file: '<줄>'`.
- `/@\s*(?:git\+|https?:|file:|ssh:)/i`: `Remote or local PEP 508 URL dependency in requirements file: '<줄>'`.
- `/(?:==\s*\*|>=\s*0(?:\.0)*(?:\s|$|[,;])|==\s*latest\b)/i`: `Unpinned version range in requirements file: '<줄>'`.
- `/^[A-Za-z0-9][A-Za-z0-9_.-]*(?:\[[^\]]+\])?\s*$/`: `Unpinned Python dependency '<줄>' without version constraint`.

## 7. 락파일 규칙

### 7.1 대응표와 보조 판정

```
MANIFEST_TO_LOCKFILES
  package.json   -> pnpm-lock.yaml, package-lock.json, npm-shrinkwrap.json, yarn.lock, bun.lock, bun.lockb
  Cargo.toml     -> Cargo.lock
  pyproject.toml -> uv.lock, poetry.lock
LOCKFILE_TO_MANIFEST (역방향)
  pnpm-lock.yaml, package-lock.json, npm-shrinkwrap.json, yarn.lock, bun.lock, bun.lockb -> package.json
  Cargo.lock -> Cargo.toml
  uv.lock, poetry.lock -> pyproject.toml
ALLOWED_LOCKFILE_HOSTS = registry.npmjs.org, registry.yarnpkg.com, crates.io, static.crates.io, index.crates.io, pypi.org, files.pythonhosted.org
```

- 추적 락파일 = 파일 이름이 `LOCKFILE_TO_MANIFEST`의 키.
- `expectedLockfileLabel(매니페스트)` = 대응표의 첫 락파일 이름(없으면 `lockfile`).
- `isDisallowedJsonStructureLine(줄)`: 위에서부터 처음 맞는 사유를 낸다.
  - `/\\u[0-9a-fA-F]{4}|\\u\{[0-9a-fA-F]+\}|\\x[0-9a-fA-F]{2}/`: `Encoded escape sequence`
  - 줄에 `\/` 포함: `Escaped slash sequence`
  - `/\\\s*$/`: `Trailing backslash line continuation`
  - `"`가 줄 안에서 닫히지 않음(`\` 이스케이프를 건너뛰고 셈): `Unclosed JSON string across line boundary`
  - 문자열 밖에 `//` 또는 `/*`: `JSONC comment smuggling`
  - `/^\s*:/`: `Split JSON member starting with ':'`
  - `/^\s*"[^"]+"\s*:\s*$/`: `Split JSON key-without-value line`
  - `/^\s*"[^"]*"\s*$/`: `Bare JSON string key without ':' on same line`

### 7.2 락파일 동기

- `hasMatchingUpdatedLockfile(매니페스트, 갱신된 경로 집합)`: 대응표에 없는 이름이면 참. 있으면 매니페스트가 있는 디렉터리에서 시작해 한 단계씩 루트까지 올라가며 `<디렉터리>/<락파일 이름>`(루트는 이름만) 중 하나가 집합에 있으면 참.
- `hasMatchingChangedManifest(락파일, 의존 변경 매니페스트 집합)`: 대응 매니페스트가 없으면 참. 집합의 매니페스트 중 이름이 대응 매니페스트이고 디렉터리가 락파일 디렉터리와 같으면 참. 대응 매니페스트가 `Cargo.toml` 또는 `package.json`이면 락파일 디렉터리가 루트(빈 문자열)이거나 매니페스트 디렉터리가 `<락파일 디렉터리>/`로 시작해도 참.

### 7.3 락파일 줄 검사 `inspectLockfileFile`

상수 정규식

```
CARGO_OFFICIAL_INDEX_QUOTED_RE = /"registry\+https:\/\/github\.com\/rust-lang\/crates\.io-index"/g
JSON_UNICODE_ESCAPE_RE = /\\u[0-9a-fA-F]{4}|\\u\{[0-9a-fA-F]+\}|\\x[0-9a-fA-F]{2}/
TRAILING_BACKSLASH_RE = /\\\s*$/
JSON_LEADING_COLON_RE = /^\s*:/
LOCKFILE_ANY_SCHEME_URI_RE = /([A-Za-z][A-Za-z0-9+.-]*):\/\/[^\s"'<>),}]+/gi
LOCKFILE_AT_PROTOCOL_RE = /@([A-Za-z][A-Za-z0-9+.-]*):([^\s"',}]+)/gi
LOCKFILE_LOCATION_FIELD_RE = /\b(?:resolved|tarball|url|download|source)["']?\s*(?:[:=]\s*|\s+)["']([^"']+)["']|\b(?:resolved|tarball|url|download|source)\s*[:=]\s*([^\s"',{}]+)/gi
LOCKFILE_VERSION_FIELD_RE = /\b(?:version|specifier)["']?\s*[:=]\s*["']?([A-Za-z][A-Za-z0-9+.-]*:[^\s"',}]+)/gi
LOCKFILE_PNPM_VERSION_LINE_RE = /^\s*["']?version["']?\s*:/
LOCKFILE_PNPM_VALID_VERSION_RE = /^\s*["']?version["']?\s*:\s*["']?(?:\d+\.[^"'\s]*|workspace:[^"'\s]*)["']?\s*$/
LOCKFILE_YAML_SMUGGLE_RE = /(?:^|[\s:,[{])![A-Za-z0-9_!-]+|(?:^|[\s:,[{])[&*][A-Za-z0-9_.-]+|:\s*[>|][+-]?\s*$|^\s*\?\s+/
LOCKFILE_YAML_DISALLOWED_VALUE_SCHEME_RE = /:\s*["']?(?:link|file|portal|exec|patch|git\+https?|git\+ssh|git|ssh|ftp):/i
LOCKFILE_YAML_FLOW_HEADER_RE = /^\s{0,4}['"]?[^:'"\n]+@[^:'"\n]+['"]?\s*:\s*\{/
LOCKFILE_PNPM_FLOW_VER_RE = /\{[^}]*\b(?:version|specifier)\s*:/i
LOCKFILE_PNPM_SNAPSHOT_ALIAS_RE = /^\s*['"]?(?!resolution['"]?\s*:)([^:'"\s]+)['"]?\s*:\s*['"]?(?:(?:npm:)?(\/?@?[A-Za-z][A-Za-z0-9_./-]*)@[^\s'",}]+|\/(@?[A-Za-z][A-Za-z0-9_.-]*(?:\/[A-Za-z0-9_.-]+)?)\/\d+[^\s'",}]*)/
LOCKFILE_SPLIT_KEY_RE = /^\s*["']?(?:resolved|resolution|tarball|url|download|source|version|specifier|link|repo|type|directory|path|editable|virtual)["']?\s*[:=]\s*$/i
LOCKFILE_BARE_SCHEME_LINE_RE = /^\s*["']?(?:link|file|portal|patch|exec|git\+https?|git\+ssh|git|ssh):/i
LOCKFILE_STRUCTURAL_BLOCK_RE = /\blink["']?\s*[:=]\s*true\b|\brepo["']?\s*[:=]\s*[^\s,}]+|\btype["']?\s*[:=]\s*["']?(?:git|directory|file|path|editable)["']?|\b(?:directory|editable|virtual)["']?\s*[:=]\s*["']?(?!\.(?:["']|\s|,|\}|$))[^\s,}]+|\{\s*[^}]*\b(?:directory|path|editable)["']?\s*[:=]/i
YARN_BUILTIN_COMPAT_PATCH_RE = /^(typescript|resolve|fsevents)@[^#\s]+#(?:~|optional!)?builtin<compat\/\1>(?:::[^"'\s]*)?$/i
YARN_BERRY_RES_RE = /^\s*resolution\s*:\s*["']([^"']+)["']/i
NPM_NODE_MODULES_OPEN_RE = /"([^"]*node_modules\/([^"]+))"\s*:\s*\{/
NPM_NAME_FIELD_RE = /"name"\s*:\s*"([^"]+)"/g
PNPM_PKG_HEADER_RE = /^\s{1,4}['"]?(\/?@?[A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_.-]+)?@[^:'"\s]+)['"]?\s*:\s*$/
BUN_ARRAY_OPEN_RE = /^\s*"([^"]+)"\s*:\s*\[(.*)$/
BUN_FIRST_STRING_RE = /^\s*"([^"]+)"/
SAFE_LOCKFILE_AT_PROTOCOLS = npm, workspace
SAFE_LOCKFILE_VERSION_PROTOCOLS = npm, workspace
```

보조 함수
- `hasUnclosedQuote(줄, 작은따옴표도 봄)`: 왼쪽부터 읽으며 `"`(그리고 옵션이 켜지면 `'`)로 문자열을 연다. `"` 안에서는 `\` 뒤 한 글자를 건너뛰고, `'` 안에서는 `''`를 건너뛴다. 줄이 끝날 때 열려 있으면 참.
- `hasYamlInlineComment(줄)`: `"`·`'` 문자열 밖(`"` 안에서는 `\` 이스케이프 건너뜀)에서, 앞 글자가 공백 또는 탭이고 위치가 0보다 큰 `#`가 있으면 참.
- `countBraceDelta(줄)`: 문자열(`\` 이스케이프 건너뜀) 밖의 `{`는 +1, `}`는 -1의 합.
- `stripPkgVersionSuffix(스펙)`: 앞쪽의 `'`, `"`, `/`와 뒤쪽의 `'`, `"`, `:`를 뗀 뒤, 둘째 글자 이후 첫 `@` 앞부분이 패키지 이름. `@`가 없으면 `null`.
- `parseYarnHeaderDescriptors(줄)`: 줄을 `trim`하고 끝의 `:`와 앞뒤 따옴표를 뗀 뒤 `,`로 나눠(빈 조각 제거) 각 조각의 따옴표를 떼고 패키지 이름을 얻는다. 이름을 못 얻는 조각이 있거나, 이름 뒤 부분이 `/^npm:[^@\s]+@/i`이거나, 조각마다 이름이 서로 다르면 "섞임 또는 별칭"(`mixedOrAliased` 참, 이름 `null`). 아니면 첫 이름.
- `extractBunExpectedPkg(키)`: 키에 `/@`가 있으면 마지막 `/@` 뒤 `@`부터, 없고 `@`로 시작하면 키 전체, 아니면 마지막 `/` 뒤.
- `extractNpmTarballPackage(URL)`: 호스트가 `registry.npmjs.org` 또는 `registry.yarnpkg.com`이고 경로에 `/-/`가 둘째 글자 이후에 있으면 경로의 첫 `/` 뒤부터 `/-/` 앞까지(퍼센트 해제)가 패키지 이름. 아니면 `null`.
- `isAllowedLockfileHttpsUrl(값, 기대 패키지, 짝 머리줄 필수)`: 값(`trim`)이 `registry+https://`로 시작하면 `registry+`를 뗀다. `https://`로 시작하지 않으면 `Lockfile source '<값>' is not an allowlisted HTTPS registry URL`. URL로 읽을 수 없으면(WHATWG `new URL`이 실패하거나, 타르볼 패키지 이름의 퍼센트 해제 `decodeURIComponent`가 예외를 던지는 경우도 같다) `Malformed dependency URL '<값>' in lockfile`. 호스트(소문자)가 허용 목록에 없으면 `Lockfile URL host '<호스트>' is outside the allowed registry allowlist`. 타르볼 패키지 이름이 있고 짝 머리줄이 필수일 때: 기대 패키지가 `null`이면 `Lockfile tarball URL for '<이름>' modified without enclosing package header in diff context`, 다르면 `Lockfile tarball package '<이름>' does not match entry '<기대>'`.

파일 종류: `package-lock.json`·`npm-shrinkwrap.json`은 npm JSON, `bun.lock`은 bun, `pnpm-lock.yaml`은 pnpm, `yarn.lock`은 yarn. npm JSON·bun은 JSON 계열, pnpm·yarn은 YAML 계열. 짝 머리줄 필수는 npm JSON, pnpm, yarn.

진행: 파일의 `hunkEvents`를 차례로 본다. `hunk_start`이면 모든 추적 상태(활성 항목 패키지, 문맥 별칭 이름, npm 중괄호 깊이, bun 항목 패키지, bun 첫 항목 대기)를 비운다. `removed`는 건너뛴다. 나머지 사건(문맥·추가)에서 먼저 상태를 갱신한다.
- npm JSON: 줄이 `NPM_NODE_MODULES_OPEN_RE`에 맞으면 마지막 `node_modules/` 뒤를 활성 항목 패키지로 하고 깊이를 `max(1, countBraceDelta)`로 하고 문맥 별칭 이름을 비운다. 아니면 활성 항목이 있을 때, 문맥 줄이고 깊이가 1이면 `NPM_NAME_FIELD_RE`의 마지막 이름을 문맥 별칭으로 기억하고, 깊이에 `countBraceDelta`를 더해 0 이하가 되면 활성 항목과 문맥 별칭 이름을 비우고 깊이를 0으로 한다.
- yarn: 줄이 공백·`#`로 시작하지 않고 `:`로 끝나면 `parseYarnHeaderDescriptors`로 활성 항목 패키지를 정한다. "섞임 또는 별칭"이고 사건이 추가이면 `Yarn lockfile header mixes distinct package names or embeds an npm alias in '<path>'`를 내고 그 줄은 끝.
- pnpm: 줄이 `PNPM_PKG_HEADER_RE`에 맞으면 그 스펙의 패키지 이름이 활성 항목 패키지.
- 사건이 추가가 아니면(문맥) bun에서만: 줄이 `BUN_ARRAY_OPEN_RE`에 맞으면 항목 패키지를 `extractBunExpectedPkg(키)`로, 같은 줄 나머지에 첫 문자열이 없으면 첫 항목 대기 참. 아니고 첫 항목 대기이고 줄이 `BUN_FIRST_STRING_RE`에 맞으면 대기 해제. 그 뒤 이 사건은 끝.

추가 줄(`raw`)은 `scrubbed` = `raw`에서 `CARGO_OFFICIAL_INDEX_QUOTED_RE`에 맞는 부분을 `""`로 바꾼 것으로 아래를 순서대로 본다. 사유를 내면 그 줄은 거기서 끝난다(`snippet`은 `raw`).
1. JSON 계열: `isDisallowedJsonStructureLine(scrubbed)`의 사유 → `<사유> in lockfile '<path>' is blocked`. npm이고 `scrubbed`에 `node_modules/`가 두 번 이상 → `Multiple node_modules entries on one line in lockfile '<path>' are blocked`. bun이고 `/"[^"]+"\s*:\s*\[/g`가 두 번 이상 → `Multiple bun lockfile entries on one line in '<path>' are blocked`.
   JSON 계열이 아니면: `JSON_UNICODE_ESCAPE_RE`, `TRAILING_BACKSLASH_RE`, `JSON_LEADING_COLON_RE` 중 하나에 맞으면 → `Encoded escape, line continuation, or leading ':' in lockfile '<path>' is blocked`.
2. YAML 계열(pnpm, yarn): `hasUnclosedQuote(scrubbed, 참)`, `hasYamlInlineComment`, `LOCKFILE_YAML_FLOW_HEADER_RE`, `LOCKFILE_YAML_SMUGGLE_RE`, `LOCKFILE_YAML_DISALLOWED_VALUE_SCHEME_RE` 중 하나 → `Disallowed YAML construct, inline comment, flow header, or local/git protocol value in lockfile '<path>'`.
3. `LOCKFILE_SPLIT_KEY_RE` 또는 `LOCKFILE_BARE_SCHEME_LINE_RE` → `Split key-without-value or bare protocol line in lockfile '<path>' is blocked`.
4. `LOCKFILE_STRUCTURAL_BLOCK_RE` 또는 `/\bgit@[^\s"',}]+/i` → `Unpinned git/local/link/directory dependency source in lockfile '<path>'`.
5. npm JSON: `scrubbed`의 `"name": "<이름>"`(`NPM_NAME_FIELD_RE`) 중 활성 항목 패키지와 다른 첫 이름 → `Lockfile entry '<활성 항목 패키지 또는 <unknown>>' sets mismatched package name '<이름>'`.
6. pnpm: (`LOCKFILE_PNPM_VERSION_LINE_RE`에 맞으면서 `LOCKFILE_PNPM_VALID_VERSION_RE`에 안 맞음) 또는 `LOCKFILE_PNPM_FLOW_VER_RE` 또는 `LOCKFILE_PNPM_SNAPSHOT_ALIAS_RE` → `Non-canonical, flow-mapped, or package-aliased version entry in pnpm lockfile '<path>' is blocked`.
7. yarn: `YARN_BERRY_RES_RE`로 얻은 값이 `/@npm:/i`를 포함하고, 그 값의 패키지 이름이 활성 항목 패키지와 다르거나 활성 항목이 없으면 → `Yarn resolution package '<이름 또는 값>' does not match entry '<활성 항목 패키지 또는 <unknown>>'`.
8. bun: 줄이 `BUN_ARRAY_OPEN_RE`에 맞으면 항목 패키지를 갱신하고, 같은 줄에 첫 문자열이 있으면 대기를 풀고 그 스펙의 패키지 이름이 있어 항목 패키지와 다르면 → `Bun lockfile entry '<항목>' resolves to mismatched package '<실제>'`. 첫 문자열이 없으면 첫 항목 대기. 열림 줄이 아니고 첫 항목 대기이며 줄이 `BUN_FIRST_STRING_RE`에 맞으면 같은 검사.
9. `LOCKFILE_AT_PROTOCOL_RE`의 각 일치: 프로토콜(소문자)이 `patch`이고 나머지가 `YARN_BUILTIN_COMPAT_PATCH_RE`에 맞으면 통과. 프로토콜이 `SAFE_LOCKFILE_AT_PROTOCOLS`에 없으면 → `Disallowed protocol '<프로토콜>:' in lockfile '<path>'`(그 줄 끝).
10. `LOCKFILE_VERSION_FIELD_RE`의 각 일치: 값의 첫 `:` 앞(소문자)이 `SAFE_LOCKFILE_VERSION_PROTOCOLS`에 없으면 → `Disallowed version/specifier protocol '<프로토콜>:' in lockfile '<path>'`(그 줄 끝).
11. 기대 패키지 = npm JSON이면 (문맥 별칭 이름, 없으면 활성 항목 패키지), 아니면 활성 항목 패키지. `LOCKFILE_LOCATION_FIELD_RE`의 각 일치(값은 그룹 1, 없으면 그룹 2의 `trim`, 빈 값은 건너뜀)에 `isAllowedLockfileHttpsUrl`을 적용해 사유가 나오면 위반(그 줄 끝).
12. `LOCKFILE_ANY_SCHEME_URI_RE`의 각 일치 전체에 `isAllowedLockfileHttpsUrl`을 적용해 사유가 나오면 위반(첫 사유 하나만).

## 8. 중복 제거와 정렬

- 중복 제거 키 = `ruleId`, `file`, `line`, `message`를 NUL(U+0000) 문자로 이은 문자열. 같은 키는 먼저 나온 것을 남긴다.
- 정렬 = `file`(UTF-16 코드 단위 비교) → `line`(숫자 오름차순) → `ruleId`(UTF-16) → `message`(UTF-16). 중복 제거 키에 `message`가 있으므로 `snippet`만 다른 두 위반은 남지 않는다.

## 9. 경로 판정 함수와 정규식 목록

모든 경로는 NFC 정규화 뒤 본다.

```
TEST_DIR_SEGMENT_RE = /^(?:test|tests|__tests__|e2e|spec|specs|evals)$/i
SOURCE_DIR_SEGMENT_RE = /^(?:src|lib|app|apps|packages|crates|pkg)$/i
EXCLUDED_NON_TEST_DIR_RE = /^(?:docs?|documentation|examples?|samples?|fixtures?|mocks?|stubs?|node_modules|vendor|third_party|dist|build|out|target|\.git|tmp|temp|archive|deprecated|disabled|backup|bak)$/i
EXEC_JS_TEST_RE = /(?:^|[./_-])(?:test|spec)\.[cm]?[jt]sx?$/i
EXEC_PY_TEST_RE = /^(?:test_[^/]+\.py|[^/]+_test\.py|conftest\.py)$/i
EXEC_RS_INTEGRATION_RE = /(?:^|\/)tests\/[^/]+\.rs$/i
EXEC_RS_OR_GO_TEST_RE = /_(?:test|spec)\.(?:rs|go)$/i
EXEC_EXACT_TEST_NAME_RE = /^(?:test|tests|spec|specs)\.(?:[cm]?[jt]sx?|py|rs|go)$/i
SNAPSHOT_FILE_RE = /\.snap$/i
MANIFEST_OR_LOCK_BASENAMES = package.json, Cargo.toml, pyproject.toml, pnpm-lock.yaml, package-lock.json, npm-shrinkwrap.json, yarn.lock, bun.lock, bun.lockb, Cargo.lock, uv.lock, poetry.lock
REQUIREMENTS_TXT_RE = /^requirements(?:[._-][A-Za-z0-9._-]+)?\.txt$/i
GATE_PATH_SEGMENTS = .github/workflows, .agent-flow/profiles, .git/hooks, .githooks, .husky, .cargo, patches, __mocks__
GATE_FILENAME_RE = /^(?:(?:vitest|vite|jest|playwright|biome|eslint|nextest|\.?ruff|\.?clippy|rustfmt|\.?lefthook|turbo|drizzle)\..*|.*\.config\.[cm]?[jt]s|.*\.config\.(?:jsonc?|ya?ml|toml)|\.eslintrc(?:\.[A-Za-z0-9._-]+)?|\.mocharc(?:\.[A-Za-z0-9._-]+)?|\.nycrc(?:\.[A-Za-z0-9._-]+)?|\.pre-commit-config\.ya?ml|tsconfig(?:\.[A-Za-z0-9._-]+)?\.json|lint-[A-Za-z0-9_.-]+|pnpm-workspace\.ya?ml|bunfig\.toml|conftest\.py|pytest\.ini|\.?mypy\.ini|tox\.ini|pyrightconfig\.json|\.flake8|deny\.toml|noxfile\.py|setup\.cfg|makefile|justfile|\.npmrc|\.yarnrc(?:\.ya?ml)?|\.pnpmfile\.[cm]?js|pip\.conf|uv\.toml|setupTests\.[cm]?[jt]sx?|test[-_.]setup\.[cm]?[jt]sx?)$/i
PROTECTED_PREFIXES = .agent-flow/profiles, .git/hooks, .githooks, .husky
```

- `isSnapshotPath`: 파일 이름이 `SNAPSHOT_FILE_RE`.
- `isInTestDirectory`: 마지막 조각을 뺀 디렉터리 조각 중 `TEST_DIR_SEGMENT_RE`에 맞는 것이 있음. `isInSourceDirectory`: 같은 방식으로 `SOURCE_DIR_SEGMENT_RE`. `isExcludedNonCollectionPath`: 같은 방식으로 `EXCLUDED_NON_TEST_DIR_RE`.
- `isExecutableTestFile`: 파일 이름이 `EXEC_JS_TEST_RE`, `EXEC_PY_TEST_RE`, `EXEC_RS_OR_GO_TEST_RE`, `EXEC_EXACT_TEST_NAME_RE` 중 하나에 맞거나, 경로 전체가 `EXEC_RS_INTEGRATION_RE`에 맞음.
- `isTestFilePath`: 파일 이름이 `MANIFEST_OR_LOCK_BASENAMES`에 있거나 `REQUIREMENTS_TXT_RE`에 맞으면 거짓. 아니면 `isExecutableTestFile` 또는 `isInTestDirectory`.
- `isGateConfigPath`: 소문자 경로가 `GATE_PATH_SEGMENTS`의 어느 항목 `p`에 대해 `p`와 같거나, `p/`로 시작하거나, `/p/`를 포함하거나, `/p`로 끝나면 참. 아니면 파일 이름(원래 대소문자)이 `GATE_FILENAME_RE`에 맞음.
- `isTestOrGatePath` = `isTestFilePath` 또는 `isGateConfigPath`.
- `isProtectedWorkerPath`: `\`를 `/`로 바꾼 소문자 경로가 `PROTECTED_PREFIXES`의 어느 항목 `p`에 대해 `p`, `./p`와 같거나, `p/`·`./p/`로 시작하거나, `/p/`를 포함하거나, `/p`로 끝나면 참.
- `isProtectedSymlinkTarget(링크 경로, 대상)`: 대상(`trim`)이 보호 경로이면 참. 아니면 링크 파일의 디렉터리와 대상을 `/`로 이어 `stripDiffPrefix = false`로 정규화한 결과(실패하면 이은 문자열)가 보호 경로이면 참.

### 9.1 건너뛰기·시험 선언·단언·억제 정규식

```
SKIP_TEST_PATTERNS
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*(?:\.\s*(?:describe|concurrent|sequential|each|for|skip|skipIf|runIf|todo|only|fixme|fails))*\.\s*(?:skip|skipIf|todo|only|fixme|fails)\b/
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\.\s*runIf\s*\(\s*false\s*\)/
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\[\s*["'`]?(?:skip|skipIf|todo|only|fixme|fails)["'`]?\s*\]/
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\.\s*(?:each|for)\s*\(\s*\[\s*\]\s*\)/
  /(?:^|[^A-Za-z0-9_$.])(?:t|ctx|context|testContext|suite|spec|describe|it|test|pytest|unittest)\s*\.\s*skip\s*\(/
  /(?:^|[^A-Za-z0-9_.])skip\s*\(\s*(?:["'`]|\))/
  /(?:^|[^A-Za-z0-9_$.])(?:xit|xtest|xdescribe|fit|fdescribe)\s*(?:\(|\[|\.)/
  /@?(?:pytest\s*\.\s*)?mark\s*\.\s*(?:skip|skipif|xfail)\b/
  /\bpytest\s*\.\s*(?:skip|xfail|importorskip)\s*\(/
  /@(?:unittest\s*\.\s*)?(?:skip|skipIf|skipUnless|expectedFailure)\b/
  /\b(?:self\s*\.\s*skipTest|(?:unittest\s*\.\s*)?SkipTest)\s*\(/
  /\b__test__\s*=\s*False\b/
  /\bcollect_ignore(?:_glob)?\b/
  /\bdef\s+pytest_(?:collection_modifyitems|ignore_collect|configure)\b/
  /\bfunc\s+TestMain\s*\(/
  /\bfunc\s+init\s*\(\s*\)/
  /\bos\.Exit\s*\(/

DEAD_TEST_BRANCH_PATTERNS
  /\bif\s*\(\s*(?:false|0)\s*\)/
  /\bif\s+false\b/
  /^\s*return\s*(?:;|undefined\s*;|Ok\s*\(\s*\(\s*\)\s*\)\s*;)?\s*$/

RUST_SKIP_PATTERNS
  /#\s*!?\s*\[\s*ignore(?:\s*=|\s*\])/
  /#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\bignore\b/
  /#\s*!?\s*\[\s*cfg\s*\(\s*any\s*\(\s*\)\s*\)\s*\]/
  /#\s*!?\s*\[\s*cfg\s*\(\s*not\s*\(\s*test\s*\)\s*\)\s*\]/
  /#\s*\[\s*should_panic\b/

RUST_CRATE_CFG_GATE_RE = /#\s*!\s*\[\s*cfg\s*\((?!\s*test\s*\))/
RUST_NON_TEST_CFG_RE = /#\s*!?\s*\[\s*cfg\s*\((?!\s*test\s*\))/

SUPPRESSION_PRAGMA_PATTERNS
  /@ts-ignore\b/
  /@ts-expect-error\b/
  /@ts-nocheck\b/
  /\beslint-disable(?:-next-line|-line)?\b/
  /\bbiome-ignore\b/
  /#\s*!?\s*\[\s*(?:allow|expect)\s*\(/
  /#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\ballow\s*\(/
  /#\s*(?:(?:ruff|flake8)\s*:\s*)?noqa\b/
  /#\s*type:\s*ignore\b/
  /#\s*pylint\s*:\s*disable\b/
  /#\s*pyright\s*:\s*ignore\b/
  /#\s*mypy\s*:\s*ignore-errors\b/

RUST_CRATE_SUPPRESSION_PATTERNS
  /#\s*!\s*\[\s*(?:allow|expect)\s*\(/
  /#\s*!\s*\[\s*cfg_attr\s*\([^\]]*\ballow\s*\(/

TEST_DECL_PATTERNS
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\(/
  /^\s*(?:async\s+)?def\s+test_[A-Za-z0-9_]+\s*\(/
  /^\s*class\s+Test[A-Za-z0-9_]*\b/
  /^\s*func\s+Test[A-Za-z0-9_]+\s*\(/

RUST_TEST_DECL_PATTERNS
  /#\s*\[\s*(?:(?:tokio|async_std|actix_rt|rstest)\s*::\s*)?test\b/
  /#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]/

ASSERTION_PATTERNS
  /\b(?:expect|assert)(?:\.[A-Za-z0-9_$]+)?\s*\(/
  /^\s*assert\b/
  /\bself\.assert[A-Za-z0-9_]+\s*\(/
  /\bt\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\s*\(/

RUST_ASSERTION_PATTERNS
  /\bassert(?:_eq|_ne)?!\s*\(/

TAUTOLOGY_ASSERTION_PATTERNS
  /\bexpect\s*\(\s*(true|false|null|undefined|\d+|"[^"]*"|'[^']*')\s*\)\s*\.\s*(?:toBe|toEqual|toStrictEqual)\s*\(\s*\1\s*\)/
  /\bexpect\s*\(\s*true\s*\)\s*\.\s*toBeTruthy\s*\(\s*\)/
  /\bexpect\s*\(\s*false\s*\)\s*\.\s*toBeFalsy\s*\(\s*\)/
  /^\s*assert\s+(?:True|1\s*==\s*1)\b/
  /\bassert!\s*\(\s*true\s*\)/
  /\bassert_eq!\s*\(\s*(true|false|\d+)\s*,\s*\1\s*\)/
```

## 10. 계약 본문과 원전의 차이 (2026-12-08 사람이 모두 정했다)

아래는 `CONTRACTS.md` §26.2의 문장과 `2026.11.p3-v2` 원전의 동작이 다르게 읽히던 곳이다. 2026-12-08 결정으로 1, 2, 3은 풀렸고 4는 구현 지침으로 남는다.

1. **해결됨(`2026.12.p1`): "결코 우회 불가" 규칙이 원전에서는 우회되던 문제.** 계약을 따르기로 했다. 소유자 예외는 `missing_lockfile_update`와 락파일 쪽 `unpinned_dependency_range`만 풀 수 있고(§3.2), `deleted_test_file`, `skipped_or_disabled_test`(모든 하위 검사), `protected_profile_or_hook_edit`, `gate_or_config_weakening`, 매니페스트 줄 검사의 `unpinned_dependency_range`는 풀 수 없다. 원전(`2026.11.p3-v2`)은 유효한 소유자 예외가 있으면 `protected_profile_or_hook_edit` 전부, `skipped_or_disabled_test`의 일부 하위 검사(`changedFiles`의 `modified` 시험 파일, Rust `cfg` 게이트, 죽은 분기, 파일 단위 셋), `gate_or_config_weakening` 전부, 락파일 짝 검사와 락파일 줄 검사를 건너뛰고, `missing_lockfile_update`와 매니페스트 줄 검사는 건너뛰지 않았다. `ruleVersion`이 `2026.12.p1`로 바뀌었으므로 `CONTRACTS.md` §26.2의 `(…, ruleVersion, …)` 결속에 따라 승인 CAS가 새로 필요하다.
2. **해결됨(`2026.12.p1`): `snippet`.** 원전을 따른다. `snippet`이 없는 위반은 `snippet` 키를 쓰지 않고(§2), 정렬 키에도 `snippet`을 넣지 않는다(§8). `CONTRACTS.md` §26.2의 문장을 이에 맞췄다.
3. **해결됨: `humanOverride`와 8필드 결속.** 판정 함수는 소유자 예외 증명 구조체와 검증기(Rust에서는 `OwnerOverrideVerifier` 트레이트, 클로저 가능)를 함께 받는다. 검증기가 없는 증명은 표현할 수 없다. 8필드 결속과 `bot_approvals` CAS 소비는 호출 쪽의 책임이며, 판정 함수는 검증기에 `baseCommit`, `headCommit`, `diffSha256`만 넘긴다. 검증기가 오류로 끝나면 호출 쪽이 `false`로 바꿔 넘긴다. Rust의 `decidedAt`은 `i64`이고 1 이상 2^53-1 이하만 유효하다.
4. **정규식과 언어 의미(구현 지침).** 정규식은 ECMAScript(`u` 플래그 없음) 문법이고 판정이 JS 문자열 의미에 기대는 곳이 있다. 이식할 때 지킬 것은 §11이다. 원전 정규식에는 뒤돌아보기가 없고, 부정 선행(`(?!…)`) 4곳과 역참조(`\1`) 3곳이 있다. 사람이 정한 방침은 이 7곳을 손으로 풀어 쓰는 것이었다. 구현은 풀어 쓰는 대신, 원전 정규식 문자열을 그대로 쓰는 작은 역추적 엔진(`server-rs/crates/af-tamper-verdict/src/jsre.rs`)으로 바꿨다. 이유: 정규식 약 150개의 JS 의미(`\s`, `\b`, `.`, 대소문자 무시, 탐욕 역추적)를 한 곳에서 같게 맞추는 편이 7곳만 손으로 푸는 것보다 오류가 적고, 외부 정규식 크레이트(`fancy-regex` 등)를 더하지 않는다. 역추적 엔진은 최악의 경우 입력 길이의 제곱 이상이 걸릴 수 있으므로(ReDoS) 판정 한 번의 정규식 실행 단계에 상한(`256 × diff 바이트 + 4,000,000`)을 둔다. 상한을 넘으면 판정은 통과가 아니라 `TamperInputError::PatternBudgetExceeded` 오류로 끝나며(실패 닫힘), 호출 쪽은 이 diff를 거절해야 한다. 원전 정규식 152개를 같은 입력 1만여 건으로 JS `RegExp`와 비교해 일치를 확인했다.

5. **자원 상한과 숫자(`2026.12.p1`).** 판정은 입력 바이트당 256단계와 기본 4,000,000단계의 정규식 단계 예산 안에서 끝나야 하고, 넘으면 통과가 아니라 `TamperInputError::PatternBudgetExceeded`로 거절한다. 같은 이유로 diff 줄 수 1,000,000(끝 줄바꿈이 만드는 빈 마지막 줄은 세지 않는다)과 위반 수 100,000(구문 오류, 매니페스트·락파일 검사, 경로 규칙 위반을 각각 한 번만 세고, 소유자 예외로 풀릴 위반도 센다)을 넘는 입력도 거절한다(원전은 무제한이라 16 MiB diff가 GB 단위 메모리를 썼다). 정상 자료(락파일, 큰 Rust 파일, 한 줄 `package.json`)의 예산 사용은 4분의 1 미만이다. 헝크 줄 번호는 JS `Number`처럼 f64로 읽고 `Number::toString`으로 쓴다(`1e21` 이상은 `1e+21`, 무한대는 `null`).
6. **이진 diff와 호출 지침(WP-13 2부).** `Binary files … differ`와 `GIT binary patch` 본문은 줄 검사를 받지 않으므로 이진 변조는 이 판정기만으로는 볼 수 없다. 호출 쪽은 `git diff --text`로 서버가 계산한 base..head diff를 평가하고 `changed_files`를 항상 넘기며 CAS 소비는 `passed` 확인 뒤에 한다.

## 11. 이식 의무 (JS 런타임 의미)

원전은 JavaScript로 돌았다. 같은 입력에서 같은 위반과 같은 해시를 내려면 다음을 지킨다.

1. **길이는 UTF-16 코드 단위다.** `snippet`의 140, `reason`의 3~500, 문자열 자르기(`slice`)가 모두 코드 단위 기준이다. 코드 단위로 자르면 서로게이트 쌍이 갈라질 수 있고, 그 뒤 `JSON.stringify`는 짝 없는 서로게이트를 `\udXXX`로 쓴다. 크기 한도 검사는 UTF-8 바이트 수(`Buffer.byteLength`, 짝 없는 서로게이트는 3바이트)다.
2. **`trim()`.** ECMAScript의 WhiteSpace(탭, VT, FF, 공백, NBSP, U+FEFF, 유니코드 `Zs`)와 LineTerminator(LF, CR, U+2028, U+2029)를 모두 지운다. 두 방향으로 Rust `str::trim`과 다르다: JS는 U+FEFF를 지우지만 Rust는 지우지 않고, Rust는 U+0085(NEL)를 지우지만 JS `trim()`은 지우지 않는다.
3. **`u` 플래그 없는 정규식.** `\b`, `\w`, `\d`는 ASCII 기준이고 `\s`는 위 WhiteSpace·LineTerminator 집합(U+FEFF 포함, U+0085 불포함)이다. Rust `regex`의 `\s`는 U+0085를 맞추고 U+FEFF는 맞추지 않으므로 그대로 쓰면 어긋난다. `.`은 LF, CR, U+2028, U+2029를 맞추지 않는다. `^`·`$`는 줄이 아니라 문자열 전체의 처음과 끝이다(`m` 플래그 없음). 대소문자 무시(`i`)는 `u` 없는 JS 방식이다. Rust `regex`의 기본 Unicode 클래스를 그대로 쓰면 판정이 달라진다(예: `/\bif\s+false\b/`가 `éif false`에 맞고, `/^\s*x/`가 `\uFEFFx`에 맞는다).
4. **문자열 비교와 정렬**은 UTF-16 코드 단위 순서다(§8). 정규화는 NFC다.
5. **URL.** `new URL`은 WHATWG URL 해석이다(호스트 소문자화, 퍼센트·IDNA 처리 포함). 퍼센트 해제 `decodeURIComponent`의 예외는 `Malformed dependency URL`이 된다(§7.3).
6. **숫자 직렬화.** `decidedAt`은 `Number.isInteger`이고 0보다 큰 `number`이며, JSON에서는 ECMAScript `Number::toString`으로 쓴다(`1e21`은 `1e+21`). 실제 값(밀리초 시각)에서는 지수 표기가 나오지 않는다.
7. **`JSON.stringify`** 직렬화는 §2에 적었다.
