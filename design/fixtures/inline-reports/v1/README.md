# 인라인 시각 보고서 공용 fixture (`v1`)

`CONTRACTS.md` §37 제5~6항과 `ADR-0040`의 B안 계약(`render_report` · `report.v1`)을 서버(S1–S4)와 4개 앱(Mac M1–M2, Web W1–W3, Android A1–A2, iOS I1–I2)이 같은 기준으로 검증하는 공용 데이터다.

## 파일 목록

| 파일 | 검증 대상 |
|---|---|
| `01-complete-report.json` | KPI·비교 막대·진행률·표 4종이 모두 담긴 정상 보고서와 표준 A2UI v1.0 와이어 |
| `02-zero-values.json` | 실제 `0`과 결측값 구분, 전부 `0`인 비교 막대(`barBps: [0, 0]`), 기준값 `0`·누락 시 증감률 생략 |
| `03-progress-boundaries.json` | `0%`, `100%`, `999/1000`, `99999/100000` 경계(미완료 상태에서 반올림으로 `100%` 금지) |
| `04-table-limits.json` | 최대 크기(6열×12행), 셀당 96자 이하 긴 한글 문구, 컴포넌트 수(95 ≤ 128)·바이트 예산 |
| `05-hostile-input.json` | `<script>`, 외부 URL, 위조 `surfaceTrust`/`approvalId`/`action`/`status`, 권한 모방, 비밀정보 거절 및 일반 셀 `"확인"` 허용 대조군 |
| `06-invalid-numbers.json` | `current > total`, `total == 0`, 음수 비교값, 중복 라벨·열 이름, 비정상 숫자, 열 개수 불일치, 빈 섹션, 미등록 키, 16 KiB 초과 거절 |
| `07-replay.json` | 저장된 `assistant_message`와 중복 `agent.item.completed` 재생 시 단일 렌더링 및 도구 재호출 0건 |
| `08-legacy-mixed-history.json` | 이전 결정 카드 턴과 별도 `report.v1` 턴이 함께 있는 대화 이력(MVP 단일 턴 미혼합 규칙) |
| `09-unknown-version.json` | 미래 `presentation: "report.v2"` 및 알 수 없는 `role`의 안전한 `block.kind: "table"` 대체 표시 |

## 공통 규칙

- 모든 정상 `report.v1` 블록은 `catalogId: "agentflow.a2ui.v1"`, `version: "1.0"`, `block.kind: "table"`을 유지한다.
- 모든 `a2ui.components`는 `Card`, `Column`, `Row`, `Text`, `Divider`만 사용한다.
- `report.v1` 블록은 답변 본문(`text`) **위**에 표시하며, 한 호출의 1~4개 블록을 한 보고서로 묶는다.
- 앱은 `a2ui.dataModel.report.barBps`(0~10000 정수)를 그대로 쓰며 표 문자열을 숫자로 다시 추측하지 않는다.
- 과거 대화 재생 시 도구 재호출·`bot_approvals` 생성·`af` 상태 변경은 0건이어야 한다.
