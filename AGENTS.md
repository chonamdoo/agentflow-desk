# Project Instructions

- 설계의 단일 정본은 `docs/design/agent-flow-v2-design.md`다. 코드가 설계와 어긋나면 설계를 먼저 고치고(PR에 §번호 명시) 코드를 바꾼다.
- 요청하지 않은 리팩터·문서를 추가하지 않는다.
- v1(`chonamdoo/agent-flow`) 코드를 복사해 오지 않는다. 재사용 모듈은 계약 테스트(설계 §18 guard)를 먼저 옮기고 통과하는 범위만 가져온다.
- 모든 개발 작업 전에 `references/v1@b421c977/README.md`의 절차대로 회귀 원장(`references/v1@b421c977/regression-ledger/ledger.md`)을 대조한다. PR 본문에 건드리는 원장 항목을 `원장 #N — 유지|변경(사유)`로 적는다. 유지하는 계약은 `guards-index.md`의 원문 guard를 읽고 v2 `tests/`에 같은 의미의 테스트를 먼저 쓴다.
- `references/`는 읽기 전용 스냅샷이다. import·실행·수정하지 않는다.

## 불변식 (설계 §4.3, 테스트로 고정)

- INV-1 `next()`는 ledger 바이트와 policy만 읽는다. 시계·env·git을 직접 읽지 않는다.
- INV-2 같은 `(ledger, policy)` → 같은 Decision.
- INV-3 leader working tree·refs는 run 수명 동안 바이트 동일.
- INV-4 task당 running attempt ≤ 1. 새 attempt 전 이전 token 폐기 + 프로세스 종료 확인.
- INV-5 `tree_hash`가 대상 sha와 다른 evidence는 매핑에 쓰지 않는다.
- INV-6 ledger는 append-only, `prev_hash` 체인.

## 하지 않을 것

- 사전 차단 규칙을 두 개(보호 경로 리터럴, 파괴 명령 도달) 밖으로 늘리지 않는다. 명령별 write-target 표를 만들지 않는다.
- lifecycle 면제(`status`/`continue`/`run`/`start`/`abort`/`reconcile`)에 새 명령을 넣지 않는다.
- 손상·미지원 스키마를 빈 상태로 읽지 않는다. 복구 명령은 모든 blocked 상태에서 통과한다.
- gate·hook 경로에서 sha256이 pin되지 않은 실행 파일(`npx @latest`, PATH 탐색)을 실행하지 않는다.
- 에이전트 자기 신고(marker, prose, `.finished` 마커)를 완료 증거로 쓰지 않는다.
- 메모리 엔진·자동 승격·시작 시 recall을 코어에 넣지 않는다(`chonamdoo/agent-flow#316`).

## 측정

- 비용 ledger(설계 §16.2)는 모든 CLI 호출에 붙는다. 미가격은 `null`, 0이 아니다.
- composition·skill의 `default` 승격은 `chonamdoo/agent-flow#409` harness의 사전등록 가설 통과로만 한다. `inconclusive`는 정식 상태다.

## 환경

- CI·개발은 Linux 컨테이너(Python 3.12, git ≥ 2.45, `unshare`). write_scope backend는 Landlock 1순위.
- 브랜치: `main` 보호, `feat/<stage>-<slug>`, PR 필수.
