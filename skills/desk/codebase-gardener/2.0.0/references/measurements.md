# 측정 신호와 근거 기록 규칙 (`references/measurements.md`)

모든 개선 후보는 관측된 수치와 출처 참조를 함께 남겨야 합니다. 추정 절감량은 실측값에 넣지 않습니다.

## 1. 측정 신호 카탈로그

### 범용 기본 4신호 (`general` · `mixed` · `coding` 공통)

| 키 | 지표·단위 | 확인 방법 및 오판 방지 기준 |
|---|---|---|
| `history` | `coveredSpan`, `missingSpan`, `retentionFromMs` | UTC 달력 기준 최근 6개월 목표와 설정 보존 기간, 실제 읽은 구간을 분리 표시. 삭제된 기록 복구를 약속하지 않음 |
| `compute` | `cpu_peak`(`ratio`), `ram_peak`(`ratio`), `waiting_peak`(`count`) | CPU 부하·메모리·대기 작업 수를 같은 시각에 대조. 전체 부하만으로 특정 작업을 지목하지 않음 |
| `tools` | `calls`(`count`), `duration_sum`(`ms`), `duration_p95`(`ms`), `retries`(`count`) | 중복·재시도·겹친 호출을 구분. 병렬 호출 합계를 실제 절약 시간으로 계산하지 않음 |
| `doc_hygiene` | `conflictCount`, `brokenLinkCount`, `missingOwnerCount` | 허용된 문서·메모·교훈만 대조. `general`에서는 코드·Git 신호를 섞지 않음 |

### 코딩 핵심 5신호 (`coding` · `mixed` 코드 패스 전용)

| 키 | 지표·단위 | 확인 방법 및 오판 방지 기준 |
|---|---|---|
| `architecture_hotspots` | `lines`, `commits100`, `cochangePairs` | `git log -n 100 --stat -- <scope>` 기준 변경 빈도와 동반 수정 쌍 확인 |
| `theo_10_violations` | `violationCount`, `ruleNumber` | [theo-10.md](theo-10.md) 항목별 실제 `file:line` 근거와 재현 경로 확보 |
| `boundary_drift` | `duplicateCount`, `driftCommits` | 단일 진실 공급원(SSOT) 어긋남과 `.agent-flow/arch-rules.toml` 누락 대조 |
| `tests` | `test_total`(`ms`), `passed`, `failed`, `ignored` | 성공 실행 중앙값 기준. 같은 조건 10회 결과와 최근 30일 결함 발견 이력 대조 |
| `ci` | `critical_path`(`ms`), `durationMs`(`ms`) | 병렬 작업 합계 대신 가장 긴 의존 경로(critical path)로 비교. 실패한 실행 제외 |

### 추가 5신호 (확장 분석 · 우선순위 보정)

| 키 | 지표·단위 | 적용 범위 | 오판 방지 기준 |
|---|---|---|---|
| `performance` | `latency_ms`, `p95_ms`, `samples` | `coding` / `mixed` | 큰 데이터·느린 망·오프라인 조건을 분리 재현. 동일 조건 전후 수치만 비교 |
| `recurrence` | `distinctRunCount`(`count`) | 공통 | 서로 다른 실행 2건 이상에서 재현된 실패만 인정. 같은 실행의 재시도·재읽기 제외 |
| `unused_code` | `inspected`, `excluded`, `unverified` | `coding` / `mixed` | 기준 커밋 전체 파일 수와 합계가 맞을 때만 전수 검사로 표기. 제외 사유 기록 |
| `cost` | `modelCost`, `infraCost`, `latency_ms` | 공통 | 같은 요청량에서 모델 비용과 서비스 비용을 분리 비교. 누락 청구 항목 확인 |
| `backlog` | `openCount`, `staleCount`, `recentActiveExcluded` | `coding` / `mixed` | 전체 페이지 대조. 최근 7일 내 관리자 활동이 있는 항목 제외. 미리보기 최대 20건 |

## 2. 관측 기록 및 전후 비교 규칙

1. **출처 인용 필수**:
   - 코드 근거: `<path>:<line>` 또는 `<path>:<start>-<end>`, 기준 커밋 SHA.
   - 명령 근거: 실제 실행한 읽기 전용 명령, 종료 코드, 핵심 출력 수치.
   - 범용 문서 근거: 문서 경로·절/줄 번호 또는 기록·대화 ID(커밋 필드는 `null`).
2. **비교 가능성 유지**:
   - `before`와 `after`는 같은 대상·지표·단위·환경·입력·표본 수를 맞춥니다.
   - 조건이 다르면 `unverifiedScope`에 차이를 적고 개선량(`improvement`)과 개선율(`improvementPct`)을 비웁니다.
   - 기준값이 `0`이면 비율 대신 차이만 적습니다. 악화된 수치도 숨기지 않고 보존합니다.
3. **`verifiedScope` vs `unverifiedScope` 분리**:
   - 실행한 명령·읽은 파일·확인한 기간만 `verifiedScope`에 넣습니다.
   - 미실행 검증·접근 불가 기기·누락 로그·추정치는 반드시 `unverifiedScope`에 남깁니다.
