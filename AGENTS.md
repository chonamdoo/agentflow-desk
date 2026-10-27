# Project Instructions

- 설계의 단일 정본은 `docs/design/agent-flow-v2-design.md`다. 코드가 설계와 어긋나면 설계를 먼저 고치고(PR에 §번호 명시) 코드를 바꾼다.
- 요청하지 않은 리팩터·문서를 추가하지 않는다.
- v1(`chonamdoo/agent-flow`) 코드를 복사해 오지 않는다. 재사용 모듈은 계약 테스트(설계 §18 guard)를 먼저 옮기고 통과하는 범위만 가져온다.
- 모든 개발 작업 전에 `references/v1@b421c977/README.md`의 절차대로 회귀 원장(`references/v1@b421c977/regression-ledger/ledger.md`)을 대조한다. PR 본문에 건드리는 원장 항목을 `원장 #N — 유지|변경(사유)`로 적는다. 유지하는 계약은 `guards-index.md`의 원문 guard를 읽고 v2 `tests/`에 같은 의미의 테스트를 먼저 쓴다.
- `references/`는 읽기 전용 스냅샷이다. import·실행·수정하지 않는다.

## 불변식 (설계 §4.3, 테스트로 고정)

- INV-1 `next()`는 ledger 바이트와 policy만 읽는다. 시계·env·git을 직접 읽지 않는다.
- INV-2 같은 `(ledger, policy)` → 같은 Decision.
- INV-3 v2 프로세스는 run 수명 동안 leader의 보호 집합(설계 §7.2에 열거; 예외는 run 전용 ref와 `.agent-flow/` 런타임 기록 경로)에 쓰지 않는다(DONE 후 단일 ff 제외). 사용자의 leader 변화는 세 축(HEAD·status·보안 digest)으로 분류하고 status 축만 승인 가능하다(#165·#169). Decision 입력은 INV-1 그대로다.
- INV-4 task당 running attempt ≤ 1. 새 attempt 전 이전 token 폐기 + 프로세스 종료 확인(제어기가 spawn한 attempt; 1단계 host 세션 attempt는 token 폐기만, 설계 §4.3).
- INV-5 `tree_hash`가 대상 sha와 다른 evidence는 매핑에 쓰지 않는다.
- INV-6 ledger는 append-only, `prev_hash` 체인.

## 하지 않을 것

- 사전 차단 규칙을 두 개(보호 경로 리터럴, 파괴 명령 도달) 밖으로 늘리지 않는다. 명령별 write-target 표를 만들지 않는다.
- lifecycle 면제(`status`/`continue`/`run`/`start`)에 새 명령을 넣지 않는다. `abort`는 면제가 아니라 own-abort 특권(#371·#372)이다.
- 손상·미지원 스키마를 빈 상태로 읽지 않는다. 복구 명령은 모든 blocked 상태에서 통과한다.
- gate·hook 경로의 실행 파일은 설계 §13의 네 등급(kit 소유 — `af` 바이너리 하나와 그것이 생성한 host 실행 자산, 인터프리터 간접 없음: sha256 pin + 실행 전 검증 / host toolchain: install 시 경로 pin + digest 관측, 차단 없음(예외 없음) / 프로젝트 도구: 대상 sha의 lockfile로 provisioning, lock 없는 필수 gate는 profile 선언 조건부 PATH + self-import / provider CLI: 경로 pin + 버전·digest 기록) 중 하나로 분류돼 있어야 한다. 미분류 PATH 탐색·`npx @latest`는 금지.
- 에이전트 자기 신고(marker, prose, `.finished` 마커)를 완료 증거로 쓰지 않는다.
- 메모리 엔진·자동 승격·시작 시 recall을 코어에 넣지 않는다(`chonamdoo/agent-flow#316`).

## 측정

- 비용 ledger(설계 §16.2)는 제어기가 spawn한 모든 모델 CLI 호출에 `cost.call`로 붙는다(spawn 전 선기록, collect 시 확정). host 세션 worker의 usage는 wrapper가 있으면 기록하고 없으면 `kind=host, usd=null` 결측으로 남긴다. 미가격·미관측은 `null`, 0이 아니다.
- composition·skill의 `default` 승격은 `chonamdoo/agent-flow#409` harness의 사전등록 가설 통과로만 한다. `inconclusive`는 정식 상태다.

## 환경

- 구현은 Rust(stable, `rust-toolchain.toml` 고정, 타깃 musl static) 단일 바이너리 `af`이며 제품 런타임 하한이 없다(인터프리터·glibc 불요). guard는 pytest black-box(구현과 독립)다. CI·개발은 Linux 컨테이너(Rust toolchain + Python 3.11–3.13 — guard(pytest)·harness·대상 프로젝트 도구(설계 §13 (iii)) 용도, CI matrix 3.11 required; git ≥ 2.43(Ubuntu 24.04 apt, 2.45 필요 기능 없음); `unshare`; Landlock ABI ≥ 2 `[추정]`, 개발 컨테이너 실측 ABI 7). write_scope backend는 Landlock 1순위.
- 브랜치: `main` 보호, `feat/<stage>-<slug>`, PR 필수.
