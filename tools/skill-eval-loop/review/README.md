# 제품 코드 리뷰 평가 빌더

다른 조건을 유지하고 REVIEW.md §3에서 선택한 한 줄을 뺀 효과를 비교한다.
빌더는 로컬 파일만 사용한다. 모델을 호출하거나 GitHub에 댓글을 달거나 운영 지침을 변경하지 않는다.

## 1. 제품 사례로 시작하기

저장소 전체 이력과 Node.js, Rust 도구가 필요하다. 저장소 루트에서 실행한다.

```sh
cargo build --locked --offline --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-skill-eval-loop
B=server-rs/target/debug/af-skill-eval-loop
P=tools/skill-eval-loop/review
OUT=$(mktemp -d)
node "$P/product.mjs" offline-demo medium > "$OUT/suite.json"
node "$P/builder.mjs" "$B" "$OUT/suite.json" > "$OUT/builder.html"
printf '%s\n' "$OUT"
```

브라우저에서 builder.html을 연다. offline-demo는 로컬 예시 식별자다.
실제 기록을 평가할 때는 원본 기록의 모델 식별자와 추론 강도에 맞춰 별도 구성을 만든다.
공급자가 다르면 모델 식별자도 구분한다. 두 조건에서 설정을 동일하게 유지한다.

| 결함 사례 | 도입 | 수정 대조 | 검토 대상 |
|---|---|---|---|
| case1 | 172536b93 | case3 · 7eb39ff15 | iOS에서 프로젝트 선택 대기 중 다음 초안에 붙인 첨부의 소유권 |
| case2 | e7edcae35 | case4 · 36a9d8db3 | 데스크톱 홈에서 다른 봇의 표시명과 겹치는 멘션 후보 |
| case5 | 7046d1773 | case6 · 47dda43bb | #1398 긴 한글 요약 뒤 최근 발언과 마지막 작업 지시 보존 |

수정 대조는 해당 결함이 수정된 변경 구간이다. 나머지 코드가 무결하다고 전제하지 않는다.
전체 PR을 검토한 결과와 구분한다. 세 사례는 평가기 검증용이며 운영 지침 삭제를 결정하기에는 부족하다.

## 2. 사례를 추가하고 검토 자료 분리하기

```sh
node "$P/history.mjs" 20
node "$P/history.mjs" "$SHA" "$FILE"
```

첫 명령은 제목에서 수정 후보를 찾는다. 두 번째 명령은 전체 커밋 해시와 저장소 상대 경로를 받아 첫 부모와의 차이를 출력한다.
수정 커밋, 이전 변경과 회귀 시험을 확인한 뒤 결함 사례와 정상 대조를 각각 넣는다.
두 조건에 같은 동작 기준과 코드 문맥을 제공한다. 변경 사례에는 예상 답, 비밀값, 사용자 데이터를 넣지 않는다.

시험 구성을 저장하면 알려진 결함을 포함한 suite.json이 생긴다.
편집한 파일로 builder.mjs를 다시 실행한다. 과제 저장은 아래 명령과 같은 plan.json을 만든다.

```sh
"$B" review-plan "$OUT/suite.json" > "$OUT/plan.json"
```

검토 입력에는 각 과제의 prompt만 사용한다. 한 과제씩 독립된 세션에 배정하고 실행 순서는 섞는다.
검토자에게 전체 계획, 구성, 빌더 파일이나 정답을 전달하지 않는다. 과제에는 비공개 코드가 포함될 수 있다.
모델별로 별도 집계한다. 중단, 인증 실패, 응답 누락을 지적이 없는 완료로 기록하지 않는다.

## 3. 검토 결과를 분류하고 채점하기

리뷰 분류에서 과제 ID로 원본 결과를 찾는다. 원본 모델과 추론 설정을 대조하고 완료된 리뷰만 분류한다.
빌더는 입력자가 확인한 정보에 의존한다. 실제 실행이나 검토자의 신원을 증명하지 않는다.
의미가 일치하는 지적은 해당 결함 ID를 고른다. 다른 실제 결함과 불필요한 지적은 따로 분류한다.
분류 내용은 창을 닫으면 사라진다. 전부 확인한 뒤 채점 자료를 저장하고 rows.json을 같은 작업 폴더에 둔다.

```sh
"$B" review-score "$OUT/suite.json" "$OUT/rows.json" > "$OUT/report.json"
node "$P/builder.mjs" "$B" "$OUT/suite.json" "$OUT/rows.json" > "$OUT/results.html"
```

- rows.json은 suiteId, taskId, model, effort, comments가 있는 객체 배열이다. 각 지적에는 text, important, bug, confirmed가 필요하다.
- bug는 알려진 결함 ID 또는 명시적 null이다. confirmed는 실제 결함으로 확인했을 때만 true다.
- 중요하다고 판단한 리뷰가 3회 중 2회 이상이면 해당 결함을 찾은 것으로 센다. 같은 리뷰의 중복 지적은 한 표다.
- lost와 gained는 지침을 뺀 뒤 놓치거나 새로 발견한 결함이다. 총점이 같을 때도 각각 확인한다.
- noise와 importantNoise는 정상 대조 리뷰당 불필요한 전체 지적과 중요 지적 수다. 지적이 없는 리뷰도 분모에 넣는다. 새로 확인한 결함은 제외하고 newFindings로 따로 센다.
- 종료 코드 0은 집계 성공을 뜻한다. 누락이나 중복, 다른 설정이 섞이면 2로 거부한다. 집계 결과로 지침을 자동 삭제하지 않는다.

## 회귀 점검

```sh
node tools/skill-eval-loop/review/regression.mjs --run
```

- `--run`은 저장소에서 핵심 오프라인 시험만 실행한다. 선택한 시험이 사라지거나 0건이면 실패한다. PR에서는 이미 실행하는 묶음을 재사용한다.
- 회귀 점검 탭에서 검증 대상과 실행 근거를 적고 판정한다. 범위를 바꿔도 전체 기록을 `regression.json`으로 저장한다. 검토 점수나 병합 승인을 대신하지 않는다.
- 모델·프롬프트·스킬 변경과 출시 전에는 허가된 실사용 기록으로 별도 판정한다. 서버 시험 성공을 실제 호출 성공으로 옮기지 않는다. UI 변경은 해당 플랫폼에서 검수한다.
- 사용자 피해를 설명하고 수정 전 실패와 수정 후 통과를 확인한 사례만 추가한다. 내부 구현이나 출력 문구에 의존하지 않는다. 대체 시험이 같은 실패를 잡거나 대상 동작이 폐기되면 구버전 시험과 참조를 함께 지운다.
