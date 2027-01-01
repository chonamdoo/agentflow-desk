# Project Instructions

## 위치 (2027-01-01)

- 이 폴더는 `agentflow-desk` 저장소의 `core/`다(#4933). 새 변경은 여기서만 한다. 옛 저장소 `chonamdoo/agentflow-core`는 이력 보관용이다. 아래에 나오는 #12 같은 이슈 번호는 옛 저장소의 번호다.
- 루트 [`AGENTS.md`](../AGENTS.md)의 공통 규칙도 적용한다. 아래의 상대 경로와 `tools/` 명령은 `core/`에서 실행한다.
- 선별 시험은 저장소 루트에서 `python3 tools/dev-check.py --parallel --wait 60 core -p <크레이트> --lib`로 한다.

## 현재 상태 (2026-11-21)

- **현재 상태(2026-11-21)**: 로컬 개발 진행 중(사용자 지시). 저장소 `chonamdoo/agentflow-core` Rust v2, 추적 정본은 #12다. 과거 2026-11-05 중단 이력은 `docs/handoff/2026-11-05-user-stop/`에 보존돼 있으며 현재 지시가 아니다.
- 기존 #105·`docs/handoff/2026-11-04/`·`docs/handoff/review-2026-11-14/SUITE-AND-REVIEW.md`는 보존된 이력이며, v1 `agent-flow` 개발은 하지 않는다(이슈 통합은 별도 승인됨).
- Stage C v2 동결 바이너리·핀·결과에 새 변경을 넣지 않는다.

## 현재 개발 정본 (2026-11-21)

- 인증·결제 설정을 변경하거나 자격 증명을 문서·로그·Git에 넣지 않는다.
- main 병합·비용 지출은 사용자 승인 뒤. 구현은 GPT-6.1 Sol, 기본 검토는 Opus 5.5로 수행하며 Fable 5.1·Astra는 사용자가 명시적으로 요청한 경우에만 호출한다.
- 로컬 검증은 `sh tools/local-ci.sh`, Mac 시험은 사용자 마지막.
- 환경은 `sh tools/dev-setup.sh`.
- 과거에 수행한 독립 리뷰 이력은 보존한다. terminal-mac은 사용하지 않는다.
- Claude Code 호환용 `CLAUDE.md`는 `@AGENTS.md` 포인터만 둔다(이 파일이 단일 지침 원본이다).

## 기본 원칙

- 설계의 단일 정본은 `docs/design/agent-flow-v2-design.md`다. 코드가 설계와 어긋나면 설계를 먼저 고치고(PR에 §번호 명시) 코드를 바꾼다.
- 요청하지 않은 리팩터·문서를 추가하지 않는다.
- v1(`chonamdoo/agent-flow`) 코드를 복사해 오지 않는다. 재사용 모듈은 계약 테스트(설계 §18 guard)를 먼저 옮기고 통과하는 범위만 가져온다.
- 모든 개발 작업 전에 `references/v1@b421c977/README.md`의 절차대로 회귀 원장(`references/v1@b421c977/regression-ledger/ledger.md`)을 대조한다. PR 본문에 건드리는 원장 항목을 `원장 #N — 유지|변경(사유)`로 적는다. 유지하는 계약은 `guards-index.md`의 원문 guard를 읽고 v2 `tests/`에 같은 의미의 테스트를 먼저 쓴다.
- 코드 작성·수정·리뷰 시 `docs/adr/0001-coding-and-design-principles.md`(기본 점검 기준 10항목·8가지 설계·작성 원칙·주석 작성 금지 원칙)를 함께 적용한다.
- `references/`는 읽기 전용 스냅샷이다. import·실행·수정하지 않는다.

## 불변식 (설계 §4.3, 테스트로 고정)

- INV-1 `next()`는 ledger 바이트와 policy만 읽는다. 시계·env·git을 직접 읽지 않는다.
- INV-2 같은 `(ledger, policy)` → 같은 Decision.
- INV-3 v2 프로세스는 run 수명 동안 leader의 보호 집합(설계 §7.2에 열거; 예외는 run 전용 ref와 `.agent-flow/` 런타임 기록 경로)에 쓰지 않는다(DONE 후 단일 ff 제외). 사용자의 leader 변화는 세 축(HEAD·status·보안 digest)으로 분류하고 status 축만 승인 가능하다(#165·#169). Decision 입력은 INV-1 그대로다.
- INV-4 task당 running attempt ≤ 1. 새 attempt 전 이전 token 폐기 + 프로세스 종료 확인(제어기가 spawn한 attempt; 1단계 host 세션 attempt는 token 폐기만, 설계 §4.3).
- INV-5 `tree_hash`가 대상 sha와 다른 evidence는 매핑에 쓰지 않는다.
- INV-6 ledger는 append-only, `prev_hash` 체인.
- INV-7 단일 소유: ws당 running attempt ≤ 1, checkout당 live binding ≤ 1(binding은 ledger의 투영, 소유 이전은 `continue --take-over`의 attempt 회전으로만), 귀속은 `(ws, attempt)`에서 유도되고 payload 라벨(`session_id`·`agent_id`·`cwd`)로 바뀌지 않는다(설계 §4.3·§5).
- INV-8 run 소유 가변 상태(ledger·lock·claim·ws·archive·secret·cache)는 run별로 분리되고, 다른 run의 동작·손상·lock 점유는 이 run의 Decision 입력과 자기 ws 쓰기 허용을 바꾸지 않는다. run 사이 공유 입력은 설계 §4.3에 열거된 것뿐이다.
- INV-9 모든 blocked·장애 상태는 resume-closed(`status`·`continue`·자기 git 동작으로 같은 run이 전진) 또는 고정 열거된 abort-only 중 하나이고, 환경 조치는 명시 범주다. 어느 층에서도 `.agent-flow/`·runtime root·중앙 ws 루트·`.git/` 아래 파일을 사람이 고치는 단계는 0이다(설계 §4.3·§14.1).

## 하지 않을 것

- 사전 차단 규칙을 두 개(보호 경로 리터럴, 파괴 명령 도달) 밖으로 늘리지 않는다. 명령별 write-target 표를 만들지 않는다.
- lifecycle 면제(`status`/`continue`/`run`/`start`)에 새 명령을 넣지 않는다. `abort`는 면제가 아니라 own-abort 특권(#371·#372)이다.
- 손상·미지원 스키마를 빈 상태로 읽지 않는다. 복구 명령은 모든 blocked 상태에서 통과한다.
- gate·hook 경로의 실행 파일은 설계 §13의 네 등급(kit 소유 — `af` 바이너리 하나와 그것이 생성한 host 실행 자산, 인터프리터 간접 없음: sha256 pin + 실행 전 검증 / host toolchain: install 시 경로 pin + digest 관측, 차단 없음(예외 없음) / 프로젝트 도구: 대상 sha의 lockfile로 provisioning, lock 없는 필수 gate는 profile 선언 조건부 PATH + self-import / provider CLI: 경로 pin + 버전·digest 기록) 중 하나로 분류돼 있어야 한다. 미분류 PATH 탐색·`npx @latest`는 금지.
- 에이전트 자기 신고(marker, prose, `.finished` 마커)를 완료 증거로 쓰지 않는다.
- 자유 문자열(SPEC 항목·plan·handoff·argv)은 append 전 공통 비밀 검사(`secret_shaped()`, 설계 §5·§13(d)) 없이 ledger에 넣지 않고, 들어간 뒤 마스킹하지 않는다(원문도 마스킹본도 0). run 중 policy 변경은 열거 키의 recorder `af policy override` fact뿐이며 pin 레코드는 불변이다(설계 §6).
- 메모리 엔진·자동 승격·시작 시 recall을 코어에 넣지 않는다(`chonamdoo/agent-flow#316`).
- 스킬을 배치(폴더)·profile 기본값으로 암묵 활성하지 않는다. 노드에 붙은 스킬은 제어기가 `render` 산출(안정 prefix)에 반드시 넣고 `render.emitted`로 기록하되, 그 fact는 완료 증거가 아니고 1단계 host 세션의 모델 도달은 채널 등급(`guaranteed|hook|offered`)으로 표시한다(설계 §8.3·§11, R14). 실제 제출은 `render.submitted`(hook·launcher가 자기 출력 바이트를 spool에 관측), 압축 뒤 유지는 `retention: observed|unknown` 표시이며 둘 다 등급을 올리거나 `next()`에 들어가는 입력이 아니다(설계 §33.1).
- 탐지 결과·env·task 산문으로 run 중 profile·gate 집합을 바꾸지 않는다. 스택 pin은 `start` 1회(`bundle.pinned.profile.stacks[]`)이고 팀 선언이 있으면 env는 진단이며, 어느 스택의 gate를 돌리는지는 pin + 제어기가 기록한 `evidence.tree.changed_paths[]`만의 순수 함수(기본 `all`)다. 탐지기는 제안이고 기록하지 않는다(설계 §7.1·§9, R15).
- provider 장애(429·529·5xx·timeout·model_not_found·부분 응답)는 attempt·round·plan 제출을 소비하지 않는다(`provider.error` + `blocked(provider_unavailable)`, 재시도 횟수는 ledger에서 계산). 환경 사유의 timeout(`verify.error`)도 1단계부터 rework가 아니라 `@blocked`다(설계 §6·§9·§14.1, product-gaps G-P1·G-P10).
- host 종류·hook 유무에 따라 완료·경계 판정이 달라지는 코드 경로를 두지 않는다. host 보고값(exit code·usage·session id·`permission_mode`)과 호환 등급은 관측·표시이지 gate·run 허용의 입력이 아니다. hook·skill 등록은 host adapter가 정한 기계 로컬·untracked 위치에만 쓰고, 팀이 저장소로 공유하는 것은 host 무관 pin 파일 하나다(설계 §8.2·§13·§16).

## 측정

- 비용 ledger(설계 §16.2)는 제어기가 spawn한 모든 모델 CLI 호출에 `cost.call`로 붙는다(spawn 전 선기록, collect 시 확정). host 세션 worker의 usage는 host transcript 관측(`status: observed_from_transcript`, 읽기만·복사 없음)으로 기록하고 관측 불가면 `kind=host, usd=null` 결측으로 남긴다. 요청 모델과 관측 모델을 분리 기록하고(`model_requested`·`model_observed`) launcher는 모델 fallback 플래그를 넘기지 않는다. 미가격·미관측은 `null`, 0이 아니다(설계 §16.2, product-gaps G-P2·G-P11).
- composition·skill의 `default` 승격은 `chonamdoo/agent-flow#409` harness의 사전등록 가설 통과로만 한다. `inconclusive`는 정식 상태다.

## 환경

- 구현은 Rust(stable, `rust-toolchain.toml` 고정, 타깃 musl static) 단일 바이너리 `af`이며 제품 런타임 하한이 없다(인터프리터·glibc 불요). guard는 pytest black-box(구현과 독립)다. CI·개발은 Linux 컨테이너(Rust toolchain + Python 3.11–3.13 — guard(pytest)·harness·대상 프로젝트 도구(설계 §13 (iii)) 용도, CI matrix 3.11 required; git ≥ 2.43(Ubuntu 24.04 apt, 2.45 필요 기능 없음); `unshare`; Landlock ABI ≥ 2 `[추정]`, 개발 컨테이너 실측 ABI 7). write_scope backend는 Landlock 1순위.
- Node ≥ 18 + npm은 npm packaging guard·`install-smoke-npm`용 개발 도구다(`af` 런타임 요구사항 아님).
- 브랜치: `main` 보호, `feat/<stage>-<slug>`, PR 필수.
