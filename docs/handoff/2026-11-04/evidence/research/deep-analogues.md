# 경로 범위 결정적 규칙 활성화 — 성숙 시스템 비교와 `af` 스킬 선택 설계 권고

작성 2026-11-03. 대상 코드는 읽기만 했고 어떤 대상 코드도 실행하지 않았다.

증거 표기:
- `코드 확인`: 아래 sha에서 해당 파일:줄을 직접 읽었다.
- `실행 확인`: 이 조사에서 실제로 실행한 것은 `gh api search/issues`(issue 제목 검색)뿐이다. 그래서 issue 목록에만 이 표기를 쓴다. 본문은 읽지 못했다(이 세션의 GitHub 접근 정책상 issue 본문 API는 403).
- `미확인`: 문서나 기억에 근거한 것, 또는 이번에 직접 읽지 않은 것.

## 0. 가져온 스냅샷

| 이름 | 저장소 | HEAD sha | 방식 |
|---|---|---|---|
| eslint | eslint/eslint | `896b8ad4f260d060a1df1e6297f4d23b2999bb6f` | sparse(`lib/config`, `lib/eslint`, `lib/cli.js`) |
| config-array | eslint/rewrite | `9aa97f2d08bfc04be62a918f1b2a67082cf03f96` | `packages/config-array` |
| semgrep | semgrep/semgrep | `692bfae4ca1bf070f7e8b603037a19886fa36b4f` | sparse(targeting·Parse_rule·Core_scan·e2e paths) |
| codeowners | hmarr/codeowners | `11d3ff2659b769bcb43ddef81a6ab19d1205d9c2` | 전체 |
| gitlab | gitlab.com/gitlab-org/gitlab | `e6815adaf3938c9e34acb79d73614768364dbe72` | sparse(`ee/lib/gitlab/code_owners`, spec) |
| bazel | bazelbuild/bazel | `25638bf7444fb24523ae5f3bc43ab60acde245a9` | sparse(PackageSpecification·CommonPrerequisiteValidator·PackageGroupTest) |
| aider | Aider-AI/aider | `5dc9490bb35f9729ef2c95d00a19ccd30c26339c` | sparse(`aider/repomap.py`, test) |
| continue | continuedev/continue | `5522c6f44ca0ac3528b37244818fbfa39b5af470` | sparse(`core/llm/rules`, `countTokens.ts`) |
| cody | sourcegraph/cody-public-snapshot | `8e20ac6c1460c08b0db581c0204658112a246eda` | sparse(prompt-builder·token) |

경로 접두는 모두 `…/scratchpad/src/<이름>/`이다. Cody 본 저장소는 비공개로 바뀌었으므로 공개 스냅샷 저장소를 읽었다(`미확인`: 스냅샷과 현행 제품이 어긋날 수 있다).

---

## 1. ESLint flat config (`@eslint/config-array`)

**선언** (`코드 확인`):
- config 객체 배열의 각 원소에 `files`(glob 또는 함수, 또는 배열 = AND)와 `ignores`가 있다.
- minimatch 옵션은 `{dot: true}`이고 `matchBase`는 주석 처리돼 있다. 따라서 패턴은 basePath 기준 상대이고 basename 매칭은 없다(`rewrite/packages/config-array/src/config-array.js:59-66`).
- `./` 접두는 정규화된다(`:255-` `normalizePattern`).
- 부정은 `ignores` 안의 `!` 접두다. **순서 의존**이다. `shouldIgnorePath`(`:513-567`)는 reduce로 동작한다. 아직 무시되지 않았으면 비부정 패턴만 보고, 이미 무시됐으면 `!` 패턴만 본다. 그래서 `["!foo.txt", "**/*.txt"]`는 foo.txt도 무시하고, `["**/*.txt", "!foo.txt"]`는 foo.txt를 살린다.

**한 경로의 평가** (`코드 확인`): `getConfigWithStatus(filePath)`(`config-array.js:1014-1252`)는 다음 순서로 판단한다.
1. 캐시를 먼저 본다.
2. basePath 밖이면 `external`이다.
3. 디렉터리가 무시되면 `ignored`다(`isDirectoryIgnored`). 디렉터리가 무시되면 그 안의 파일은 되살릴 수 없다.
4. 전역 ignores(키가 `ignores` 하나뿐인 객체)에 걸리면 `ignored`다.
5. 배열을 순서대로 돌며 일치하는 인덱스를 모은다.
   - `files`가 없는 객체는 universal이다.
   - "universal 패턴"(`*`, `!…`, `…/**`, `…/*`, 정규식 `:1067`)만으로 일치한 객체는 `matchFound`를 세우지 않는다. 다른 객체가 구체 패턴(예: `*.js`)으로 일치할 때만 함께 적용된다(`:1128-1198`).
6. `matchFound`가 없으면 `unconfigured`다.

**다중 일치** (`코드 확인`):
- 일치 인덱스를 배열 순서대로 `schema.merge`로 접는다(`:1232-1243`). 뒤의 것이 이긴다.
- 키마다 병합 전략이 다르다. `rules`는 severity만 덮어쓰면 앞의 옵션을 보존한다(`eslint/lib/config/flat-config-schema.js:453-500`).
- 같은 이름의 plugin을 다른 객체로 다시 정의하면 충돌 오류를 던진다(`TypeError "Cannot redefine plugin"`, `:384-404`). "조용히 덮어쓰기"와 "충돌 오류"가 키별로 갈린다.

**결정성·캐시** (`코드 확인`):
- 입력은 (config 배열, basePath, filePath)뿐이다.
- 캐시는 두 층이다. `filePath → 결과`와 `matchingConfigIndices.toString() → 결과`이고, 결과는 `Object.freeze`다(`:1218-1250`).
- 같은 인덱스 집합은 같은 병합 결과라는 사실을 캐시 키로 쓴다. 우리 설계에서 기록 키로 쓸 만한 착상이다.

**설명 가능성**:
- `--print-config <file>`은 `calculateConfigForFile`로 최종 병합 결과만 출력한다(`eslint/lib/cli.js:239-256`). "어느 객체 때문인가"는 출력하지 않는다(`코드 확인`).
- 내부 `debug("Matching config found …")` 로그가 근거를 주지만 사람이 읽기 어렵다.
- 별도 도구 `@eslint/config-inspector`가 이 틈을 메운다(`미확인`; 관련 요청 #18039 "Improved debugging tools for flat configs" `실행 확인`).

**예산**: 없음. 모든 일치를 병합한다.

**테스트** (`코드 확인`): `rewrite/packages/config-array/tests/config-array.test.js:2495-2543`.
- "negated pattern comes after matching pattern" → `matched`
- "negated pattern comes before" → `ignored`
- `:2730` "only patterns ending with /** → unconfigured"

**함정** (`실행 확인`, 제목 기준):
- #18475 "Unexpected file matching behavior when using `ignores` without `files`"
- #19093 "not clear how ignoring files works"
- #19691 "isPathIgnored does not obey files and ignores"
- #18372 "flat configs … applying rules that were scoped to other directories"

공통 원인은 두 가지다. 같은 `ignores` 키가 형제 키 유무에 따라 전역과 지역 두 의미를 가지고, universal 패턴 예외가 있다.

**교훈**:
- (a) 같은 키에 문맥별 의미를 겹치지 말 것.
- (b) 순서 의존 부정은 직관을 깨므로 피할 것.
- (c) 병합 결과뿐 아니라 일치 근거도 출력할 것.
- (d) 일치 인덱스 집합은 결과의 정준 키가 된다.

## 2. semgrep `paths: include/exclude`

**선언** (`코드 확인`):
- 규칙의 `paths: {include: [glob], exclude: [glob]}` 외의 키는 오류다(`src/parsing/Parse_rule.ml:183-210`).
- 내부 타입은 `{require; exclude}`다. 주석에 "include라고 부르지만 실은 require"라고 적혀 있다(`src/rule/Rule.ml:571-580`).
- glob은 Gitignore/Semgrepignore 규칙으로 해석하고 project root 기준 ppath에 적용한다.
- **고정의 모호성**: gitignore 규칙상 `a/b`처럼 중간에 `/`가 있으면 왼쪽 고정이다. semgrep은 `legacy_rule_filtering = true`로 이를 미루고, "곧 `/a/b`로 해석된다. `**/a/b`나 `/a/b`로 명시하라"는 경고를 낸다(`Parse_rule.ml:143-181`). 방언을 바꾸는 데 deprecation 기간이 필요했다는 증거다.
- 규칙 `paths` 안의 `!` 부정은 지원하지 않는다. `Include_filter.mli`에는 "Negated patterns are not supported as they wouldn't make much sense here"라고 적혀 있다(`src/targeting/Include_filter.mli:15-16`). `Include_filter`는 CLI `--include`와 규칙별 필터 양쪽에 쓰인다는 주석이 있다.

**평가** (`코드 확인`): `Filter_target.filter_paths`(`src/targeting/Filter_target.ml:49-73`)는 다음 순서다.
1. exclude 중 하나라도 일치하면 false다. 문서에 "exclusion takes precedence"라고 되어 있다.
2. require가 비었으면 true다.
3. 아니면 require 중 하나와 일치해야 한다.

순서와 무관하고 단순하다. 다만 `is_filterable_DEPRECATED`가 거짓인 경로는 "bypass all filters!"로 true다. 이것은 **fail-open**이다.

**전역 집합과의 결합** (`코드 확인`): `Core_scan.rules_for_target`(`src/core_scan/Core_scan.ml:893-912`)은 이 순서로 걸러 교집합을 만든다.
1. 언어(analyzer)로 거른다.
2. product로 거른다.
3. `respect_rule_paths`이면 규칙별 `paths`로 거른다.

전역 대상 집합(CLI `--include`·`--exclude`, `.semgrepignore`)은 그보다 앞서 `Find_targets`에서 만들어진다(`Include_filter.mli:20-21` 주석 "applied before all of these filters"). git blob origin은 커밋별 경로 중 하나라도 통과하면 통과다(`:883-886`).

**다중 일치**: 규칙은 서로 독립적이고 병합이 없다. 통과한 모든 규칙이 실행된다.

**설명 가능성**:
- `Log.debug "glob pattern found in rule"`(`Parse_rule.ml:180`)이 있다.
- 어떤 파일이 어떤 규칙에서 제외됐는지 보고하는 기능은 열린 요청이다: #7765 "Report files excluded by rules" (`실행 확인`). `Core_scan.ml:330-352` 주석에도 "TODO: detect if a target was fully skipped because no rule"이 남아 있다(`코드 확인`).

**예산**: 없음.

**테스트** (`코드 확인`):
- `cli/tests/default/e2e/rules/paths.yaml`에 8개 규칙이 있다. 예: `file-excluded-directory-included`는 exclude `excluded.*`와 include `included/`의 조합이다.
- `test_paths.py:44`는 결과 JSON을 스냅샷으로 대조한다.

**함정** (`실행 확인`):
- #3782 "Relative `paths` are not handled properly"
- #6835 "Include/exclude patterns matching on start/end"
- #6494 "pre-commit hook ignores includes/excludes"

모두 고정 의미와 기준 경로 문제다.

**교훈**:
- (a) include = any, exclude = veto, 순서 무관 구조가 가장 설명하기 쉽다.
- (b) 기준 경로와 고정 규칙을 처음부터 하나로 고정하라. 나중에 바꾸면 deprecation이 필요하다.
- (c) 필터를 적용할 수 없는 입력을 통과시키지 말라(fail-open 금지).
- (d) "왜 제외됐나" 보고는 나중에 붙이기 어렵다.

## 3. CODEOWNERS (hmarr/codeowners, GitLab)

**hmarr (Go)** (`코드 확인`):
- 선언은 gitignore 방언이다. 매칭 패턴 픽스처가 `testdata/patterns.json`에 있다.
  - `foo` → 어느 깊이든 일치한다.
  - `/foo` → 루트에 고정된다.
  - `foo/` → 디렉터리만 일치한다.
  - 중간에 `/`가 있으면 암묵 고정이다("multi-segment (implicitly left-anchored)").
  - `***`는 오류다(`match.go:69-80`).
- 와일드카드가 없는 `/`로 시작하는 리터럴은 정규식 없이 접두 비교로 빠르게 처리한다(`match.go:17-60`).
- 평가: `Ruleset.Match`가 배열을 **뒤에서부터** 돌아 첫 일치를 반환한다. 마지막 일치가 이긴다(`codeowners.go:118-131`).
- 부정 `!`은 없다. GitHub 문법에도 없다.
- 일치한 규칙 하나의 `Owners[]` 전체가 결과이고, 여러 규칙을 합치지 않는다.
- `Rule.LineNumber`를 보존한다. 설명은 "몇 번째 줄 규칙"으로 한다.

**GitLab (Ruby, 오픈 소스 EE 디렉터리)** (`코드 확인`):
- 섹션 `[Name]`, 선택 섹션 `^[Name]`, 승인 수 `[Name][2]`, 섹션 기본 owner가 있다.
- 패턴 정규화(`ee/lib/gitlab/code_owners/file.rb:171-189`):
  - `*` → `/**/*`
  - `/`로 시작하지 않는 패턴 → `/**/` 접두
  - `/`로 끝나는 패턴 → `**/*` 접미
- `!pattern`은 **제외 항목**이다(`file.rb:144-149`). owner가 필요 없다.
- 같은 패턴이 다시 나오면 delete 후 재삽입해 끝으로 옮긴다. "last match wins"가 삽입 순서를 따르게 하기 위해서다(`file.rb:128-141`).
- 평가(`pattern_index.rb:24-60`): 섹션마다 trie 후보를 수집한 뒤 `File.fnmatch?(FNM_DOTMATCH|FNM_PATHNAME)`로 검사한다.
  - 일치한 비제외 항목 중 `line_number`가 가장 큰 것 하나가 결과다.
  - 일치한 **제외 항목이 하나라도 있으면 그 섹션 전체가 이 경로에 대해 빠진다**. 순서와 무관하다.
  - 결과는 섹션당 최대 1개 항목이고, 여러 섹션은 모두 누적된다.
- 즉 섹션 안은 last-wins 단일 선택, 섹션 사이는 합집합이다.

**결정성**: 입력은 파일 내용과 경로뿐이다. 순수하다.

**예산**: 없음.

**테스트** (`코드 확인`):
- hmarr `match_test.go`가 `testdata/patterns.json`의 (pattern, path → bool) 표를 돈다.
- GitLab `ee/spec/lib/gitlab/code_owners/file_spec.rb:560` "uses the last matching entry (last match wins)", `:43` "excludes patterns correctly per section", `:539` "handles nested path exclusions correctly".

**함정**:
- hmarr #42 "patterns crashes on paths containing square brackets [param]", #47 "^ character"(`실행 확인`). 방언의 메타문자 처리 문제다.
- GitLab issue는 GitHub 밖이라 검색하지 않았다(`미확인`).

**교훈**:
- (a) "섹션 안 단일 선택 + 섹션 간 합집합"은 상호배타 변형과 누적 지침을 함께 표현하는 검증된 모양이다.
- (b) (pattern, path, expected) 표 픽스처는 구현과 독립된 계약 테스트로 그대로 쓸 수 있다. 우리 pytest guard에 들어맞는다.
- (c) 제외를 순서 무관 veto로 둔 GitLab 선택은 semgrep·Bazel과 같다.

## 4. Bazel `visibility` / `package_group`

**선언** (`코드 확인`, `src/main/java/com/google/devtools/build/lib/packages/PackageSpecification.java`):
- 문자열 형태는 다음뿐이다. **glob이 없다.**
  - `//pkg`: 단일 패키지
  - `//pkg/...`: 하위 트리
  - `public`, `private`
  - 각 형태에 `-` 접두를 붙이면 negative다(`:50-57`, `fromString :125-157`).
- `.bzl` visibility에서는 negative를 금지한다(`:234-250`).
- 선언은 load 단계에서 정적으로 파싱된다.

**평가** (`코드 확인`): `PackageGroupContents.containsPackage`(`:553-585`)는 다음 순서다.
1. negative를 **먼저 전부** 본다. `hasNegativeAllPackages`, 단일 negative 집합, 하위 트리 negative 순이고, 하나라도 맞으면 false다.
2. 그다음 positive를 본다.

주석에 "package_group semantics require we check all negatives no matter what"이라고 적혀 있다(`:481-485`). **순서와 무관하게 negative가 이긴다.**
- 의존 간선마다 `CommonPrerequisiteValidator.isVisibleToPrerequisite`가 검사한다(`src/main/java/com/google/devtools/build/lib/analysis/CommonPrerequisiteValidator.java:360-415`).
  - 같은 논리 패키지면 통과한다.
  - 아니면 visibility 목록의 어느 `PackageGroupContents`가 포함하든 통과한다. 그룹 사이는 합집합이다.

**다중 일치**: 불리언 판정이라 병합이 없다. negative가 veto한다.

**설명 가능성** (`코드 확인`):
- 실패 메시지가 "target X is not visible from target Y"를 보고하고(`:471`), 수정 안내 문장도 함께 낸다(`:662`, `:685` "Although the dependency is not visible to the location being checked, it is visible …").
- 판정 근거를 오류에 넣는 방식이다.

**결정성**: 입력은 BUILD 파일과 라벨이고, 순수하다. 결과는 Skyframe이 캐시한다(`미확인`).

**예산**: 없음.

**테스트** (`코드 확인`): `src/test/java/com/google/devtools/build/lib/packages/PackageGroupTest.java:184-205` `testNegative`는 `["-//four","-//three","//one","//two"]`를 선언했을 때 one·two는 true, three·four는 false임을 확인한다. negative를 앞에 써도 결과가 같다.

**함정**: 검색 결과 0건(`실행 확인`; 질의 범위가 좁았을 수 있다).

**교훈**:
- (a) 선언 언어를 일부러 빈약하게(패키지·하위 트리만) 두면 평가가 O(규칙)이고 설명이 자명하다.
- (b) negative 우선은 선언 순서 버그를 원천 차단한다.
- (c) 실패 메시지에 근거와 처방을 넣는다.

## 5. IDE 어시스턴트 컨텍스트 엔진

### 5.1 Aider repo-map (`aider/repomap.py`, `코드 확인`)

**선언**: 규칙이 아니라 tree-sitter tag 그래프다. 선언 대신 점수를 계산한다.
- personalization은 chat 파일, mentioned 파일, 경로 구성요소가 mentioned ident와 일치하는 파일에 준다(`:374-445`).
- 간선 가중치(`:487-514`):
  - mentioned ident ×10
  - 긴 snake/camel 이름 ×10
  - `_` 접두 ×0.1
  - 정의가 5개를 넘는 ident ×0.1
  - referencer가 chat 파일 ×50
- 랭킹은 `nx.pagerank(G, weight, personalization, dangling)`이다(`:519-529`). 실패하면 personalization 없이 재시도한다.

**예산 강제**: `get_ranked_tags_map_uncached`(`:629-706`).
- 랭크 순 tag 목록의 **접두 길이**를 이진 탐색한다. 초기 `middle = max_map_tokens // 25`다.
- 다음 조건이면 채택한다: `num_tokens <= max` 이면서 지금까지 최대, 또는 `pct_err < 0.15`.
- **즉 예산을 최대 15% 넘는 결과도 채택한다.** `pct_err < 0.15`이면 곧바로 종료한다.
- 토큰 수는 200자 이상이면 줄 1/100 표본으로 **추정**한다(`:89-101`).
- 먼저 버려지는 것은 랭크 하위 tag와 파일이다. 단 "중요 파일"(README 등, `filter_important_files`)은 항상 앞에 놓인다(`:656-662`).
- chat 파일이 없으면 예산을 `map_mul_no_files=8`배로 키운다. 이때 `max_context_window - 4096` 이하로 제한한다(`:120-132`).

**결정성**: 깨지는 지점이 넷이다.
- `refresh="auto"`이면 **직전 계산 시간(`map_processing_time > 1.0`, 벽시계)**이 캐시 사용 여부를 결정한다(`:590-625`).
- tag 캐시는 mtime 기반이다.
- 토큰 추정은 표본 기반이다.
- PageRank는 부동소수 반복이다.

동률은 `sorted(key=(rank, name))`로 정한다(`:548-550`). 같은 입력·같은 캐시 상태면 대체로 재현되지만, 기록된 입력의 순수 함수는 아니다.

**설명 가능성**: 없음. 랭크 값을 사용자에게 보여주지 않고 `dump`가 주석 처리돼 있다.

**테스트**: `tests/basic/test_repomap.py`의 `test_repo_map_refresh_auto`(`:106`)와 `test_get_repo_map_with_identifiers`(`:163`)다(`코드 확인`, 내용은 일부만 읽음).

**함정** (`실행 확인`): #2394 "Stuck Processing repo map", #3465 "Typescript file crashes repo-map", #3487 SQLite 캐시 문제. 예산 초과 자체를 다룬 issue는 찾지 못했다(`미확인`).

**교훈**:
- (a) 순위 + 접두 절단은 단조적이고 설명하기 쉽다.
- (b) 그러나 추정 토큰, 허용 오차 초과, 벽시계 캐시는 결정성과 기록 가능성을 깬다. 우리는 **정확 바이트 수**를 쓰고 **초과 0**이어야 한다.

### 5.2 Continue rules (`core/llm/rules/getSystemMessageWithRules.ts`, `코드 확인`)

**선언**: rule 파일 front-matter에 `globs`(문자열 또는 배열), `regex`(내용 매칭), `alwaysApply`가 있다. 규칙 정책 `off`가 있다.
- 부정은 `!` 접두다. 순서와 무관하다: 양성 중 하나 일치 AND 음성 전부 불일치(`:19-53`). 양성이 없으면 "음성에 안 걸리면 일치"다.
- minimatch 기본 옵션이라 `dot:false`다. 경로 기준(절대 URI 대 상대)이 명시돼 있지 않다.

**평가**: `shouldApplyRule`(`:213-269`)은 다음 순서다.
1. policy `off`이면 false다.
2. 전역(`alwaysApply:true`, 또는 루트 `.continue/`의 globs·regex 없는 규칙)이면 true다.
3. 경로가 없으면 false다.
4. 비루트 규칙은 규칙 파일 디렉터리로 경로를 거른 뒤 glob/regex를 검사한다.

디렉터리 판정 `isFileInDirectory`는 **디렉터리 마지막 이름에 대한 부분 문자열 검사**(`filePath.includes(dirName + "/")`)다(`:104-129`). 다른 위치의 같은 이름 디렉터리에도 일치하는 거짓 양성이다.

**입력 경로의 출처**: 사용자 메시지 코드블록에서 추출한 경로와 context item URI다(`:280-296`). 모델이나 사용자 산문이 입력이 되므로, 우리가 금지하는 "산문으로 활성화"에 해당한다.

**다중 일치**: 모두 적용하고, 필터 순서대로 system message에 `\n\n`으로 이어 붙인다(`:353-360`). 충돌 처리는 없다.

**예산** (`core/llm/countTokens.ts:485-549`):
- 규칙에는 예산이 없다.
- system message는 "non-negotiable"로 먼저 차감된다. 남는 공간이 음수면 **throw**한다("Not enough context available to include the system message…", `:497-508`).
- 남는 예산은 오래된 history부터 버리는 것으로 맞춘다(`:521-531`).
- 따라서 규칙이 너무 많으면 history가 먼저 사라지고, 끝내 요청이 실패한다. 이것이 fail 선택지의 실례다.

**설명 가능성**: `appliedRules` 메타데이터(본문 제외)를 반환해 UI에 표시한다(`:362-366`). 왜 일치했는지는 반환하지 않는다.

**테스트** (`코드 확인`):
- `getSystemMessageWithRules.vitest.ts:39` "should combine directory restriction with explicit globs", `:233` "should prioritize 'off' policy over alwaysApply and directory restrictions"
- `nestedDirectoryRules.vitest.ts:75` "should NOT apply nested directory rules to files outside that directory"

**함정**: 검색 상위 결과에 규칙 매칭 issue는 없었다(`실행 확인`). 앞에서 말한 부분 문자열 거짓 양성은 코드 읽기에서 나온 추론이다(`코드 확인`, 재현은 `미확인`).

**교훈**:
- (a) 부정 의미(veto, 순서 무관)는 좋다.
- (b) 디렉터리 귀속은 부분 문자열이 아니라 정규화된 경로 접두로 해야 한다.
- (c) 입력 경로를 산문에서 추출하지 말 것.
- (d) "규칙은 무예산·필수"로 두면 실패가 요청 시점에 터진다. 미리(plan/start) 검사할 것.

### 5.3 Sourcegraph Cody (공개 스냅샷, `코드 확인`)

**예산 구조**: `TokenCounter`(`lib/shared/src/token/counter.ts:92-240`)가 풀을 나눈다.
- preamble·input·user·corpus 풀이 따로 있다.
- corpus = input × `CORPUS_CONTEXT_ALLOCATION = 0.6`(`constants.ts:20`).
- `updateUsage`는 성공 여부와 사유 문자열(예: "corpus context tokens exceeded remaining …")을 반환한다.

**채우기 순서** (`vscode/src/chat/chat-view/prompt.ts:55-105`):
1. preamble
2. transcript 메시지 쌍(최근부터 역순, 한도에서 중단)
3. 사용자 명시 context(@-mention)
4. corpus(검색) context
5. 남으면 이전 턴 context(history)

**항목별 판정** (`vscode/src/prompt-builder/index.ts:205-288` `tryAddContext`):
- ignore 필터에 걸리면 `ignored`다.
- 중복이면 건너뛴다.
- 토큰 한도를 넘으면 **그 항목만 건너뛰고(`continue`) 다음 항목을 계속 시도한다**. 즉 first-fit이다.
- 건너뛴 항목은 `content = undefined`, `isTooLarge = true`, `isTooLargeReason = reason`이 되고 `ignored`에 들어간다.
- 결과는 `{added, ignored, limitReached}`이고 UI에 `used`/`ignored`로 표시된다.

**결정성**: 순위는 입력 목록 순서 그대로다(검색 엔진의 순위는 원격·비공개, `미확인`). 테스트에서만 `sortContextItemsIfInTest`로 정렬한다(`:217`). 운영 순서가 비결정적일 수 있다는 방증이다.

**테스트** (`코드 확인`): `vscode/src/prompt-builder/index.test.ts:141` "stops adding message-pairs when limit has been reached", `:24` "throws an error when trying to add corpus context before chat input". 후자는 채우기 순서 자체를 계약으로 둔 예다.

**함정**: 저장소가 스냅샷이라 issue 추적을 하지 않았다(`미확인`).

**교훈**:
- (a) 출처별 고정 우선 계층과 풀 분리를 쓴다.
- (b) 넘친 항목을 버리되 **사유와 함께 기록하고 UI에 노출**한다. 이것이 우리 `af skill why`의 선례다.
- (c) first-fit(건너뛰고 계속)은 큰 상위 항목 대신 작은 하위 항목이 들어가는 역전을 만든다. 결정적이지만 설명이 한 단계 더 필요하다.

---

## 6. 대상별 비교 요약

| 대상 | 선언 | 부정 | 다중 일치 | 결정성 입력 | 설명 | 예산·초과 |
|---|---|---|---|---|---|---|
| ESLint | `files`/`ignores` minimatch, basePath 상대, `dot:true` | `ignores` 안 `!`, **순서 의존** | 배열 순서 병합, 뒤가 이김, 키별 전략·충돌 오류 | 배열 + basePath + path. 캐시 키 = 일치 인덱스 | `--print-config`(결과만), debug 로그 | 없음 |
| semgrep | `paths.include/exclude` gitignore 방언, root 상대 | 규칙 paths엔 `!` 없음, exclude가 veto | 규칙 독립, 전역 집합 ∩ 규칙 필터 | 규칙 + ppath. 비필터 대상은 fail-open | debug 로그. "제외 보고"는 열린 요청 | 없음 |
| CODEOWNERS | gitignore 방언 | GitHub 없음. GitLab `!`은 섹션 veto(순서 무관) | 섹션 안 last-wins 1개, 섹션 간 합집합 | 파일 + 경로 | 줄 번호 | 없음 |
| Bazel | `//pkg`, `//pkg/...`, `public`/`private`, glob 없음 | `-` 접두, **negative 우선**(순서 무관) | 그룹 합집합(불리언) | BUILD + 라벨 | 실패 메시지에 근거·처방 | 없음 |
| Aider | 규칙 없음, tag 그래프 + PageRank | — | 점수순 | 그래프 + mtime 캐시 + **벽시계** + 추정 토큰 | 없음 | 이진 탐색 접두, **+15% 허용**, 하위 랭크부터 버림 |
| Continue | `globs` + `regex` + `alwaysApply` + 디렉터리 | `!` veto(순서 무관) | 전부 연결 | **산문에서 추출한 경로** | `appliedRules` | 규칙은 무예산, 넘치면 history 삭제 → throw |
| Cody | 출처 계층(user > corpus > history) | ignore 필터 | 목록 순 first-fit | 목록 순서(운영 순서 미보장) | `used`/`ignored` + 사유 | 풀 분리, 넘친 항목 건너뛰고 계속 |

공통 결론:
1. 부정은 **순서 무관 veto**가 다수파다(semgrep·Bazel·GitLab·Continue). 순서 의존 부정(ESLint·gitignore)은 issue를 낳는다.
2. 고정·기준 경로를 하나로 못 박지 않으면 나중에 deprecation이 필요하다(semgrep).
3. 선택된 이유와 버려진 이유를 사유와 함께 남기는 쪽(Cody·Bazel)이 운영 문제를 줄인다.
4. 예산 처리는 결정적 순위 + 접두 절단(Aider), first-fit + 사유 기록(Cody), 필수 + 실패(Continue) 셋이다. 어느 것도 "기록된 입력의 순수 함수 + 정확 바이트 + 초과 0"을 함께 만족하지 않는다.

---

## 7. `af` 스킬 선택 설계 권고

### 7.1 전제 (우리 설계와 AGENTS.md에서)

- 스킬은 노드에 명시적으로 attach된 것만 후보다. 배치나 profile 기본값으로 암묵 활성하지 않는다(AGENTS.md, 설계 §11·§33.9).
  - 따라서 `paths:`는 **attach된 스킬을 좁히는 필터**이지 새 스킬을 켜는 경로가 아니다.
- 이미 같은 모양의 선례가 있다. "어느 스택의 gate를 돌리는가 = pin + 제어기가 기록한 `evidence.tree.changed_paths[]`의 순수 함수"(AGENTS.md R15). 스킬 선택도 그 형태를 그대로 따르는 것이 일관적이다.
- host 종류나 hook 유무로 판정이 달라지는 경로를 두지 않는다(AGENTS.md, §8.2·§16).
  - **hook 이벤트의 경로를 선택의 직접 입력으로 쓰면 이 원칙을 어긴다.** hook 없는 host에서 다른 선택이 나오기 때문이다.
  - hook 경로는 spool → `continue`가 fact로 수집한 뒤에만 쓸 수 있다. §33.10 spool 원칙과 같다.
- write_scope glob 전개는 이미 V35에 "glob 전개, 리터럴 경로 기준"으로 정의돼 있다(설계 §10).

### 7.2 선언 (모든 안에 공통)

`manifest.yaml`에 다음을 둔다.

```yaml
applies:
  phases: [plan, work, review]   # 생략 = 전부
  paths:                          # 생략 = 경로 무관(노드 attach만으로 적용)
    include: ["crates/af-ledger/**", "**/*.rs"]
    exclude: ["**/tests/fixtures/**"]
  priority: 50                    # 정수, 기본 0. 동률은 name 사전순
```

방언 규칙:
- 항상 **저장소 루트 상대, 왼쪽 고정**이다. gitignore의 "슬래시 없으면 아무 깊이" 규칙을 쓰지 않는다. 깊이 무관은 `**/`로 명시해야 한다. semgrep이 deprecation으로 치른 비용을 피하기 위해서다.
- `*`와 `?`는 `/`를 넘지 않는다. `**`는 세그먼트 전체로만 쓴다(`a**b` 거부). `[...]` 문자 클래스, `{a,b}`, `!`는 허용하지 않는다.
  - hmarr #42·#47처럼 메타문자가 함정이 되므로 최소 방언으로 둔다.
  - Bazel처럼 빈약한 선언이 설명을 쉽게 만든다.
- dotfile도 일치한다(ESLint `dot:true`와 같다). 대소문자를 구분한다.
- 부정은 `exclude` 목록 하나뿐이다. 순서와 무관하고 **exclude가 veto**한다(semgrep·Bazel·GitLab 다수파). `include` 안의 `!`는 `start`에서 rc 2(`unsupported_manifest`)다.
- 경로는 NFC나 대소문자로 정규화하지 않는다. 바이트 비교다. `..`, 절대 경로, 비UTF-8 경로는 manifest 오류다.
- 구현 후보는 Rust `globset`(`literal_separator(true)`)이다(`미확인`: 위 제한 방언을 정확히 표현하는지와 musl 빌드 영향은 PR에서 확인해야 한다). 단 의미는 아래 표 픽스처로 고정하고, 라이브러리 기본값에 기대지 않는다.

### 7.3 평가 입력

```
select(bundle.pinned.skills, node_attach, phase, P) → Selection
P = expand(write_scope, tree@base_oid) ∪ evidence.tree.changed_paths[] (기록된 것만)
```

- `write_scope`는 plan fact에 있는 glob이다. V35와 같은 규칙으로 `base_oid` 트리에 전개해 리터럴 경로 집합으로 만든다.
- 새 파일을 만드는 task라서 전개 결과가 빈 경우에는, write_scope glob 자체의 **고정 접두 디렉터리**를 가상 경로 `prefix/`로 넣는다.
  - GitLab trie의 `static_prefix`와 같은 기법이다.
  - 스킬 패턴과는 "접두 아래로 일치 가능"(glob 교집합 근사)으로 비교한다. 이 근사는 보수적으로 둔다. 일치 가능하면 포함한다.
- `changed_paths`는 제어기가 기록한 것만 쓴다. hook PreToolUse의 대상 경로는 spool 관측 → `continue` 수집으로 fact가 된 뒤에만 다음 render 입력이 된다.
- 경로 무관 스킬(`paths` 생략)은 P와 무관하게 통과한다(Continue의 `alwaysApply`에 해당).
- 하나의 스킬은 P 중 **하나라도** include 일치 AND exclude 불일치면 적용된다.
  - 이것은 경로마다 따로 평가하는 ESLint와 다르다. 우리 단위는 파일이 아니라 task·attempt의 render이기 때문이다.

### 7.4 우선순위와 예산 — 세 안

여기서 "예산 B"는 기본 10,000 B이며 hook 주입당 상한이다.

**안 A — 실패(fail-closed, Continue형을 앞당긴 것)**
- 일치 스킬 바이트 합이 B를 넘으면 그 task는 `plan.rejected{skill_budget_exceeded}`, 또는 render 시점에는 `blocked`가 된다.
- 장점:
  - 선택이 곧 일치 집합이라 설명이 가장 단순하다.
  - "지침이 잘렸다"는 일이 없다.
- 단점:
  - 20개 이상 × 4–20 KB 스킬이면 흔히 막힌다.
  - task 분할을 강요하는데, 그것을 결정하는 것이 사람이나 planner다.
  - blocked 사유를 새로 추가해야 한다. INV-9의 resume-closed 분류도 필요하다(재plan으로 전진).
- 영향 범위: plan validator(V 신설), blocked 사유 enum, §10·§14.1.

**안 B — 순위 + 접두 채택 + 나머지는 포인터 (권고)**
- 전순서(total order)는 다음 키로 정한다:
  - ① 경로 무관(노드 attach) 스킬 먼저
  - ② `priority` 내림차순
  - ③ attach 선언 순서
  - ④ name 사전순
- 이 순서로 **접두가 B − 포인터 예약분에 들어가는 동안** 본문을 넣는다. 첫 초과 지점부터는 전부 **포인터**가 된다.
  - 포인터는 `<<<skill-ref name sha256 bytes "af skill show <name>">>>`, 약 120 B다.
  - first-fit을 쓰지 않는다. Cody식 역전이 생기지 않게 해 "k번째부터 포인터"라는 한 문장으로 설명되게 한다.
- 포인터 예약분 = (일치 수 − 본문 수) × 포인터 크기다. 반복 계산으로 고정점을 구하되, 접두 길이가 단조 감소하므로 종료한다.
- 포인터조차 B에 다 들어가지 않으면 안 A의 실패로 떨어진다. 이 경우는 `start`나 plan 시점에 정적으로 탐지할 수 있다.
- 경로 무관 스킬 합이 단독으로 B를 넘으면 `start`에서 rc 2다. pin 시점 검사이고 genesis 전이다.
- 장점:
  - 항상 초과 0이고, 결정적이며, 설명이 단조적이다.
  - 모델은 포인터로 나머지 스킬을 **요청할 수 있다**. 다만 그 읽기는 완료 증거가 아니다.
- 단점:
  - 포인터 스킬은 모델 도달 등급이 `offered`로 떨어진다.
  - `priority`가 팀 간 군비경쟁이 될 수 있다. 팀 pin 파일에 `priority` override를 두면 완화된다.
- 영향 범위: manifest 스키마(`applies`), render P3 블록(skill-ref 블록 신설 → `render_format` 버전 상승, golden 코퍼스 갱신), 새 fact 1종, CLI `af skill why`/`show`.

**안 C — 정적 분할(plan 시점 확정, 런타임 재계산 없음)**
- `plan.validated` 시점에 task마다 write_scope로 선택을 확정하고 fact로 기록한다. render는 그 fact만 읽는다. 런타임 `changed_paths`는 선택에 반영하지 않고 "범위 밖 경로 일치 스킬"을 진단으로만 남긴다.
- 장점:
  - 선택이 attempt 동안 불변이라 prefix 캐시와 `render.emitted`가 안정된다. 안정 prefix 요구(§8.3)와 맞는다.
  - 재현이 가장 쉽다.
- 단점:
  - worker가 write_scope 밖이나 새 디렉터리를 건드릴 때 해당 스킬이 빠진다. 다만 write_scope 밖 쓰기는 원래 위반 경로다.
  - 1단계 host 세션처럼 plan이 없는 경로에서는 입력이 빈다.
- 영향 범위: plan validator, fact 1종. render는 변경이 작다.

**권고: 안 B의 순서·포인터 규칙 + 안 C의 시점.**
- 선택은 attempt 시작(render 생성) 때 한 번 계산한다. P는 그 시점 ledger의 `write_scope` 전개 ∪ 기록된 `changed_paths`다. attempt 중에는 고정한다(안정 prefix).
- 그 뒤 기록된 `changed_paths`가 선택을 바꿀 경우에는 **다음 render 세대**(`compact|resume` 재주입이나 다음 attempt)에서만 반영한다. 반영했다는 사실은 fact의 `inputs` 차이로 드러난다.
- 안 A의 실패는 "포인터조차 초과"와 "경로 무관 합 초과"라는 정적으로 판정 가능한 경우에만 쓴다. 이 두 경우는 start나 plan에서 미리 거부한다.

### 7.5 설명 가능성

`af skill why <path>... [--task T] [--phase P] [--attempt N] [--json]`.
- 출력은 스킬마다 다음을 담는다.
  - `decision ∈ {body, pointer, excluded_by_path, excluded_by_phase, not_attached}`
  - 근거: 일치한 include 패턴과 그 인덱스, veto한 exclude 패턴, 일치에 쓰인 입력 경로가 write_scope 전개분인지 changed_paths인지
  - 예산 위치: 전순서 순번, 누적 바이트, 포인터 전환 지점
- 근거를 결과와 함께 내는 형태다. Bazel 실패 메시지와 Cody `isTooLargeReason`이 선례이고, ESLint `--print-config`처럼 결과만 내지 않는다.
- `--attempt N`은 기록된 fact를 읽어 **그때의** 선택을 보여준다. 기본값은 현재 ledger로 다시 계산한 결과이며, 기록과 다르면 `drift`를 표시한다.
- 같은 순수 함수를 render와 why가 공유한다. why에 별도 구현을 두지 않는다.

### 7.6 결정성과 기록

새 fact `skill.selected`를 둔다(이름은 가칭, 설계 §5 타입 집합 추가가 필요하다 — 설계 선개정 대상):

```
skill.selected{
  attempt, phase, generation,
  algo: "skill-select/1",                # 방언·순서 규칙 버전
  bundle_skills_digest,                  # pin된 manifest+본문 digest(이미 bundle.pinned에 있음)
  budget_bytes,
  inputs: {write_scope_digest, base_oid,
           paths_digest, paths_n, paths[≤50], truncated},
  selected: [{name, sha256, bytes, cause: attach|path, matched: {include_idx, path_idx}}],
  pointed:  [{name, sha256, bytes, rank}],
  excluded_n
}
```

- 이 fact는 **완료 증거가 아니고 `next()` 입력도 아니다.** `render.emitted`와 같은 등급의 관측 기록이다(AGENTS.md 스킬 조항).
- 자유 문자열(경로)은 append 전에 `secret_shaped()` 검사를 거친다. 걸린 경로는 digest에만 반영하고 `paths[]`에서 빼며 `truncated: true`로 둔다.
- 재생 guard(pytest black-box)는 같은 ledger 접두와 bundle에서 `af skill why --attempt N --json`이 기록된 `selected`/`pointed`와 바이트 단위로 같음을 확인한다. INV-2의 스킬판이다.
- 모든 비교는 정확 바이트로 한다. 토큰 추정, 벽시계, mtime 캐시는 입력에서 금지한다(Aider 반례).
- 캐시가 필요하면 키를 (`bundle_skills_digest`, `phase`, `일치 집합`)으로 둔다(ESLint 인덱스 키 착상). 다만 계산이 O(스킬 × 경로)라 1단계에서는 불필요하다.

### 7.7 계약 테스트로 먼저 고정할 것 (guard 후보)

1. 방언 표 픽스처 `tests/fixtures/skill_paths.json` (pattern, path → bool). hmarr `patterns.json` 형식을 따르되 우리 방언으로 새로 쓴다. 고정, `**`, dotfile, 슬래시 없는 패턴은 루트 한정, 메타문자 거부를 다룬다.
2. exclude veto 순서 무관: include/exclude 배열 순서를 뒤집어도 같은 결과(Bazel `testNegative` 동형).
3. 접두 포인터 규칙:
   - 큰 상위 스킬이 넘치면 그 뒤의 작은 하위 스킬도 포인터다(first-fit 역전 금지).
   - 출력 바이트 ≤ B.
4. 결정성: 같은 입력에서 두 번 render한 바이트와 fact가 같다. env·시계 변화가 무영향이다.
5. host 독립: hook 유무로 다른 두 설치에서 같은 ledger면 같은 `skill.selected`다.
6. 정적 거부: 경로 무관 합 > B, 또는 포인터 합 > B이면 start/plan에서 rc 2. 그때 아무것도 쓰지 않는다.

### 7.8 남은 불확실성

- 10,000 B가 host별 `additionalContext`의 실제 상한인지는 이 조사에서 확인하지 않았다(`미확인`). 설계 §33.13 측정값을 확인해야 한다.
- write_scope glob과 스킬 glob의 "일치 가능" 근사는 보수적으로 두기로 했다. 그래도 거짓 양성 비율은 실측하지 않았다(`미확인`).
- 이 권고는 설계 §5(fact 타입), §8.3·§33(render 블록), §10(validator), §11(manifest)의 선개정이 필요하다. AGENTS.md 규칙에 따라 코드보다 설계를 먼저 고쳐야 한다. 회귀 원장 대조도 아직 하지 않았다(이번 작업은 조사 전용).
