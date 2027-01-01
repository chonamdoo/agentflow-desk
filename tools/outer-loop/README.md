# 프로젝트별 리뷰 점검

Git 이력이 있는 프로젝트에서 병합 후 변경을 추적하는 선택형 도구입니다. 소스는 Rust이며 예약 실행에 모델 계정이 필요하지 않습니다. 리뷰 기준, 승인 수, 브랜치와 병합 상태를 바꾸지 않습니다. 분석 대상은 해당 프로젝트의 Git 이력입니다. GitHub 이슈 본문, 사용자 대화, 앱 장애 통계는 수집하지 않습니다.

## 실행

소스에서 빌드할 경우 저장소 루트에서 다음 명령을 사용합니다. 배포 묶음에 실행 파일이 있으면 빌드를 생략합니다.

```sh
python3 tools/dev-check.py --parallel --wait 60 build --locked --manifest-path server-rs/Cargo.toml -p af-review-gate --bin af-review-gate
```

프로젝트마다 별도의 비공개 결과 폴더를 지정합니다. 대상 Git 저장소의 최상위 폴더에서 실행합니다. 앱에도 이 폴더를 등록합니다. 하위 폴더로 등록한 프로젝트에는 상위 폴더의 보고서를 표시하지 않습니다. 전체 이력이 있는 Git 저장소와 git 명령이 필요합니다.

```sh
umask 077
BIN=/absolute/path/to/af-review-gate
OUT="$HOME/Library/Application Support/AgentFlow/ExampleProject"
"$BIN" outer-loop daily "$OUT" refs/heads/main
```

기본 예시는 로컬 main을 읽습니다. 다른 브랜치를 쓰면 그 이름을 지정합니다. `origin/main`을 넘기면 원격 main을 확인하고 누락된 커밋을 가져옵니다. 인증이 필요한 저장소에서는 해당 컴퓨터의 기존 Git 설정이 필요합니다. 원격 확인 실패 시 현재 결과로 대체하지 않습니다.

## 매일 실행

macOS에서는 묶음 폴더에서 아래 명령을 한 번 실행합니다. 설치가 끝나면 즉시 한 번 실행하고, 로그인한 계정에서 현지 시간 오전 9시마다 실행합니다. 로그아웃 중에는 동작하지 않습니다. 설치된 복사본은 자동 업데이트되지 않습니다.

```sh
sh install-mac.sh /absolute/path/to/project ./af-review-gate refs/heads/main
```

네 번째 인자로 프로젝트에 맞는 사례 JSON 경로를 선택할 수 있습니다. 다른 프로젝트에 Nara 전용 사례를 복사하지 마세요. 설치 시 출력한 경로가 설치 폴더입니다. 그 아래 `results`가 결과 폴더입니다. 다른 운영체제에서는 같은 daily 명령을 해당 시스템의 스케줄러에서 실행합니다. GitHub Actions가 필요하지 않습니다.

예약을 해제하려면 설치 경로 마지막 16자리로 KEY를 지정하고 다음 명령을 실행합니다. 기존 평가 파일은 보존합니다.

```sh
LABEL="local.agentflow.outer-loop.$KEY"
launchctl bootout "gui/$(id -u)/$LABEL"
mv "$HOME/Library/LaunchAgents/$LABEL.plist" "$HOME/Library/Application Support/AgentFlow/OuterLoop/$KEY/disabled.plist"
```

## 결과와 피드백

- `status.json`의 state가 ok인지 먼저 봅니다. 실패 시 이전 보고서를 유지합니다. 실행 중, 실패, 36시간이 지난 자료는 MCP에서 차단합니다.
- `latest.md`는 사람이 읽는 요약입니다. `latest.json`은 전체 후보와 기준 커밋을 담습니다. `history`에는 UTC 날짜별 요약 한 건을 저장합니다.
- 최근 28일 중 14일 이상 지난 첫 부모 경로의 코드 변경만 분모에 넣습니다. 문서와 시험 등은 기존 추적기의 제외 규칙을 사용합니다. 949줄 이하는 작은 변경입니다. 직접 수정 연결 수는 병합 내부 수정까지 포함한 수에 이미 들어 있습니다.
- 같은 줄을 고친 커밋은 원인 후보입니다. 이름 변경이나 리팩터링도 섞입니다. 누락된 연결이나 아직 후속 수정이 없는 변경을 정상 사례로 단정하지 않습니다.
- 프로젝트 소유자가 원인과 수정의 **전체 커밋 해시**를 검토한 뒤 다음과 같이 판정합니다. 선택지는 true_defect, false_positive, non_reviewable_escape, unclear입니다. 같은 쌍은 마지막 선택이 반영됩니다.

```sh
"$BIN" outer-loop label "$OUT" "$ORIGIN_SHA" "$FIX_SHA" true_defect
```

다음 집계에서 확인된 결함 중 등록되지 않은 원인 커밋은 `needs-case.json`에 표시됩니다. 후보 기간이 지난 뒤에도 소유자의 판정 파일은 `feedback`에 남습니다. 자동으로 초기화하거나 사용자 자료를 외부로 보내지 않습니다.

## 공통 평가와 선택 연결

- `cases.json`에는 검토한 사례만 넣습니다. 원인 커밋의 부모 base, 원인 head, 수정 fix, 변경 파일과 줄 번호, 재현 조건을 적습니다. Nara 개발용 두 예시는 형식 참고용이며 제품 사용자의 기본 사례가 아닙니다. 정상 대조군은 사람이 확인하고 expected_findings를 빈 배열로 둡니다.
- 모델 없이 변경 위치와 최근 28일 안에 있는 원인 커밋의 14일 이내 수정 연결을 점검합니다. 연결 누락은 오류로 처리합니다. 과거 사례도 입력 파일에는 남습니다.
- 어떤 리뷰어라도 기존 af-review-gate 형식의 봉인된 평가 사례와 저장된 리뷰를 `replay/cases`, `replay/cassettes`에 두면 매일 오프라인으로 채점합니다. 자료가 없으면 미측정입니다. 두 폴더는 동일한 프로젝트와 동일한 평가 묶음만 사용하세요. 모델별 비교는 결과 폴더를 분리합니다.
- `eval-input.yaml`은 선택형 평가 도구에 전달할 입력입니다. CLI를 지원하는 사용자만 프로젝트에서 `claude code-review eval init --add-cases "$OUT/eval-input.yaml"`로 확인한 사례를 등록합니다. 평가 실행과 비용 승인은 별도입니다. 이 도구의 채점 결과는 공통 점수와 자동 합산되지 않습니다.
- 설치 폴더의 `mcp.json`은 외부 도구 등록용 예시입니다. 기존 설정을 덮어쓰지 않습니다. 프로젝트 안에서 시작하는 stdio 클라이언트에 해당 항목만 등록합니다. 다른 프로젝트에서는 시작을 거부합니다. 허용한 클라이언트가 모델에 도구 결과를 보낼 수 있으므로 신뢰하는 프로젝트에만 등록합니다. 사용 중인 앱의 외부 도구 승인과 연결 검사를 따릅니다.
- 이 서버는 `project-review` 스킬 하나만 제공합니다. 도구 목록에서 `skills_get`을 찾은 뒤 `{"id":"project-review","version":"1.0.0"}`을 전달합니다. 스킬을 직접 지원하는 클라이언트는 `skills/list`, `skills/get`, `resources/read`를 사용할 수 있습니다. 집계는 `review_outcomes`, 후보는 `review_candidates`로 조회합니다. 두 도구 모두 인자는 빈 객체입니다.
- 앱은 등록된 프로젝트에서 `GET /api/projects/{id}/review-outcomes`를 호출합니다. 서버는 등록 경로의 해시와 보고서 소유 프로젝트를 확인합니다. 소유자와 페어링한 일반 모바일에서 조회할 수 있습니다. 응답은 후보 조회와 같으며 최신 후보를 최대 10개 포함합니다. 조회는 모델을 실행하거나 판정을 변경하지 않습니다.
- 표준 설치에서는 위 설치 스크립트의 결과를 읽습니다. 별도 데이터 폴더를 지정했다면 그 폴더 아래 `OuterLoop/<key>/results`를 집계 경로로 사용합니다. `key`는 프로젝트의 실제 절대 경로를 줄바꿈 없이 SHA-256으로 계산한 앞 16자리입니다.
- 권한 부족은 403, 미등록 프로젝트나 미연결 결과는 404, 오래되었거나 확인할 수 없는 결과는 503입니다.

## 모델 공통 평가 빌더

검토할 Git 프로젝트 루트에서 실행합니다. 일일 수집을 한 번 성공한 뒤 소유자가 검토한 사례만 `$OUT/cases.json` 배열에 넣습니다. `desk-cases.json`은 개발 저장소 예시입니다. 다른 프로젝트에서는 그 프로젝트의 커밋을 사용합니다.

- `name`은 고유한 사례 이름입니다. `base`는 변경 직전 첫 부모, `head`는 원인 변경, `fix`는 후속 수정의 전체 커밋 해시입니다. `expected_findings`의 각 항목에는 `file`과 새 파일의 1부터 시작하는 `line`을 넣습니다. 확인한 정상 대조군은 `fix`를 생략하고 빈 배열을 사용합니다.
- 선택 항목 `review_files`에는 검토할 변경 파일의 정확한 상대 경로 목록을 넣습니다. 생략하면 전체 diff가 들어갑니다. 같은 범위와 같은 맥락을 모든 모델에 제공합니다. 파일을 좁힌 점수는 해당 범위만 설명합니다. 이 옵션은 공통 평가 입력용이며 외부 평가 도구로 내보내지 않습니다.
- 빌드는 이 사례들을 코드 리뷰에서 찾을 수 있었던 결함 또는 정상 대조군으로 확인한다는 뜻입니다. 근거가 불명확한 후보는 제외합니다. 예정된 자동 수집에서는 확인과 모델 호출을 수행하지 않습니다.

```sh
"$BIN" outer-loop build "$OUT" "$OWNER" 2026-12-17
```

출력의 `prompts` 폴더에는 요청별 텍스트 파일이 있습니다. 내부에 실제 코드가 있습니다. 전송 전 민감한 내용과 크기를 확인하고, 허용된 환경에서만 실행합니다. 원본 프로젝트나 사례 폴더에 접근할 수 없는 세션에 텍스트만 전달합니다. 정답, 판정 메모, 후속 수정과 함께 보내지 않습니다.

모델마다 빈 응답 폴더를 사용합니다. 각 `<request>.txt`에 대한 응답을 같은 이름의 `<request>.json`으로 저장합니다. 아래 예시에서 request는 입력에 있는 값을 그대로 사용합니다. 지적이 없으면 findings는 빈 배열입니다.

```json
{"request":"0123456789abcdef","findings":[{"path":"math_ops.py","line":3,"message":"덧셈 대신 뺄셈을 반환합니다."}]}
```

서버나 모델 이름을 코드에 등록할 필요가 없습니다. JSON 본문 또는 `result`, `response`, `message.content`, `choices[0].message.content`, `output_text`에 담긴 JSON 문자열을 읽습니다. 나머지 형식은 위 구조로 변환합니다. 다음 명령은 저장된 응답만 읽습니다.

```sh
"$BIN" outer-loop grade "$OUT" "$PROVIDER" "$MODEL" "$ANSWERS"
```

- 응답 누락, 요청 불일치, 해석할 수 없는 JSON이 있으면 새 점수를 기록하지 않습니다. 변경 줄 밖의 지적이나 빈 설명이 섞이면 해당 사례의 형식 점수를 실패로 기록하고 탐지 성공에서 제외합니다.
- 기존 평가기로 결함 위치 탐지율, 정상 사례의 오탐, 형식 준수율을 계산합니다. 지적 내용의 의미가 맞는지는 사람이 별도로 검토합니다. 분모가 없으면 미측정입니다.
- `sets/<seal>/scores.json`에 공급자와 모델별 최근 점수를 기록합니다. 공급자와 모델 이름은 실행자가 입력합니다. 실제 모델 사용을 인증하는 서명은 아닙니다. 재현용 결과는 `runs/<run>`에 보관합니다. 사례나 프롬프트가 다른 집계는 분리됩니다.
- `review_outcomes`의 `model_scores`에서 조회합니다. 다음 일일 집계에서도 결과를 읽습니다. `review_score`는 기존 단일 재생 자료 전용입니다. 기존 `eval score`로 같은 점수를 확인할 수 있습니다.

```sh
"$BIN" eval score --cases-dir "$OUT/sets/$SEAL/cases" --cassettes-dir "$OUT/sets/$SEAL/runs/$RUN"
```
