# 프로젝트별 리뷰 점검

Git 이력이 있는 프로젝트에서 병합 후 변경을 추적하는 선택형 도구입니다. 소스는 Rust이며 예약 실행에 모델 계정이 필요하지 않습니다. 리뷰 기준, 승인 수, 브랜치와 병합 상태를 바꾸지 않습니다. 분석 대상은 해당 프로젝트의 Git 이력입니다. GitHub 이슈 본문, 사용자 대화, 앱 장애 통계는 수집하지 않습니다.

## 실행

소스에서 빌드할 경우 저장소 루트에서 다음 명령을 사용합니다. 배포 묶음에 실행 파일이 있으면 빌드를 생략합니다.

```sh
python3 tools/dev-check.py --parallel build --locked --manifest-path server-rs/Cargo.toml -p af-review-gate --bin af-review-gate
```

프로젝트마다 별도의 비공개 결과 폴더를 지정합니다. 대상 프로젝트의 최상위 폴더에서 실행합니다. 전체 이력이 있는 Git 저장소와 git 명령이 필요합니다.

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

네 번째 인자로 프로젝트에 맞는 사례 JSON 경로를 선택할 수 있습니다. 다른 프로젝트에 Desk 전용 사례를 복사하지 마세요. 설치 시 출력한 경로가 설치 폴더입니다. 그 아래 `results`가 결과 폴더입니다. 다른 운영체제에서는 같은 daily 명령을 해당 시스템의 스케줄러에서 실행합니다. GitHub Actions가 필요하지 않습니다.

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

- `cases.json`에는 검토한 사례만 넣습니다. 원인 커밋의 부모 base, 원인 head, 수정 fix, 변경 파일과 줄 번호, 재현 조건을 적습니다. Desk 개발용 두 예시는 형식 참고용이며 제품 사용자의 기본 사례가 아닙니다. 정상 대조군은 사람이 확인하고 expected_findings를 빈 배열로 둡니다.
- 모델 없이 변경 위치와 최근 28일 안에 있는 원인 커밋의 14일 이내 수정 연결을 점검합니다. 연결 누락은 오류로 처리합니다. 과거 사례도 입력 파일에는 남습니다.
- 어떤 리뷰어라도 기존 af-review-gate 형식의 봉인된 평가 사례와 저장된 리뷰를 `replay/cases`, `replay/cassettes`에 두면 매일 오프라인으로 채점합니다. 자료가 없으면 미측정입니다. 두 폴더는 동일한 프로젝트와 동일한 평가 묶음만 사용하세요. 모델별 비교는 결과 폴더를 분리합니다.
- `eval-input.yaml`은 선택형 평가 도구에 전달할 입력입니다. CLI를 지원하는 사용자만 프로젝트에서 `claude code-review eval init --add-cases "$OUT/eval-input.yaml"`로 확인한 사례를 등록합니다. 평가 실행과 비용 승인은 별도입니다. 이 도구의 채점 결과는 공통 점수와 자동 합산되지 않습니다.
- 설치 폴더의 `mcp.json`은 외부 도구 등록용 예시입니다. 기존 설정을 덮어쓰지 않습니다. 프로젝트 안에서 시작하는 stdio 클라이언트에 해당 항목만 등록합니다. 다른 프로젝트에서는 시작을 거부합니다. 허용한 클라이언트가 모델에 도구 결과를 보낼 수 있으므로 신뢰하는 프로젝트에만 등록합니다. 사용 중인 앱의 외부 도구 승인과 연결 검사를 따릅니다.
- `project-review/SKILL.md`는 도구 해석을 위한 선택형 안내입니다. 스킬 배포를 지원하지 않는 클라이언트에서도 두 도구를 직접 조회할 수 있습니다. 앱에 서명된 기본 스킬로 배포된 상태는 아닙니다. MCP와 모델이 없는 사용자도 로컬 보고서와 판정 명령을 사용할 수 있습니다.
