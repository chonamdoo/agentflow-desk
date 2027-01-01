# 1단계 결정 D1–D5(r1) 적대적 리뷰 — GPT-6.1-sol (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/stage1-gaps-recommendation.md` r1 "결정 필요". 처분은 r2 끝의 리뷰 C·D 처분표.

**r1 전체를 그대로 승인하는 것은 권하지 않습니다.** D3의 1단계 선택은 타당하지만, D1·D2·D4·D5에는 계약 충돌이나 승인 범위에 포함해야 할 추가 결정이 있습니다.

파일은 수정하지 않았고, `references/`를 실행·import하지 않았습니다. 아래 공격 시나리오는 실행하지 않았으며 `[추정]`으로 표시했습니다. 링크의 줄 번호는 현재 파일 기준입니다.

1. **high / D1 / `run_commits`는 worker가 바꿀 수 있는 현재 ref tip을 신뢰하므로, 주장한 위장 ff 차단을 보장하지 못한다.**

   **주장·시나리오:** `[추정]` 1단계 worker가 int 브랜치에 F를 커밋하고, 한 셸 호출 안에서 동적 경로로 leader를 F까지 ff한 다음 int 브랜치를 이전 base로 되돌린다. 제어기 관측 시 F는 현재 run ref tip에서 도달하지 않는다. 같은 브랜치·조상·leader reflog 조건도 성립하여, worker 코드가 leader에 들어갔는데 허용 이동으로 분류된다. r1이 명시한 “leader에서 직접 commit” 잔여와 별개로, **int에서 만든 커밋의 유입도 우회 가능**하다.

   **근거:** 현재 tip 기반 판정과 “기계적으로 닫는다”는 주장은 [추천안:30](docs/design/proposals/stage1-gaps-recommendation.md:30), 1단계 int의 worker 쓰기 허용은 [추천안:141](docs/design/proposals/stage1-gaps-recommendation.md:141)에 있다. 반면 정상 ff를 허용해야 한다는 #89 원문 guard는 [test_host_write_boundary.py:2088](references/v1@b421c977/tests/test_host_write_boundary.py:2088)이다.

   **대안:** b′를 유지하되 `run_commits`를 보안 경계로 표현하지 말고 보조 탐지로 한정한다. 프로덕트의 leader 무쓰기를 보장하려면 N=1 worker도 실행 전부터 OS 경계를 적용해야 한다. 문자 그대로의 INV-3인 옵션 a는 정상 사용자 pull까지 막으므로 더 좋은 대안이 아니다.

2. **high / D1 / `status`의 관측 fact 기록과 ledger 무쓰기가 동시에 요구된다.**

   **주장·시나리오:** 사용자가 leader를 편집한 뒤 `status`를 호출한다. G2대로 observation fact를 append하면 G7·G20의 무쓰기 계약을 위반한다. append하지 않고 기존 ledger에 없는 drift를 `next()`의 Decision에 반영하면 INV-1·INV-2를 위반한다. `observation_seq`에 결속한 승인 token도 어느 영속 기록을 가리키는지 정해져 있지 않다.

   **근거:** fact 생산자로 `continue/status`를 함께 지정한 [추천안:29](docs/design/proposals/stage1-gaps-recommendation.md:29), [추천안:152](docs/design/proposals/stage1-gaps-recommendation.md:152)와, ledger 쓰기를 금지한 [추천안:97](docs/design/proposals/stage1-gaps-recommendation.md:97), [추천안:159](docs/design/proposals/stage1-gaps-recommendation.md:159)가 충돌한다. 정본은 fact 기록을 `continue`에 배정한다([정본:162](docs/design/agent-flow-v2-design.md:162), [정본:196](docs/design/agent-flow-v2-design.md:196)).

   **대안:** `status`는 ledger 기반 상태와 비영속 관측 보고서를 구분해서 출력한다. `continue`가 관측·보고 결속을 영속화한 뒤 승인 처리와 `next()`를 수행하도록 한 가지 절차로 고정한다. `status`의 캐시를 승인 권한의 정본으로 삼아서는 안 된다.

3. **high / D1 / `git clean -fdx`의 결과를 “hook_integrity로 멈출 뿐”이라고 설명한 것은 하네스 배치에서는 사실과 다르다.**

   **주장·시나리오:** 하네스에서 사용자가 leader를 clean하면 `.agent-flow/` 아래 hook뿐 아니라 ledger·evidence·비용 기록도 삭제될 수 있다. 이는 진행 일시 정지가 아니라 **재진입 정본과 감사 자료의 소실**이다. 삭제된 hash chain은 `blocked(hook_integrity)`로 복구되지 않는다.

   **근거:** 진행만 멈춘다는 설명은 [추천안:27](docs/design/proposals/stage1-gaps-recommendation.md:27)에 있지만, 정본은 하네스 ledger를 project 내 `.agent-flow/runs/<run_id>/`에 배치한다([정본:173](docs/design/agent-flow-v2-design.md:173)). ledger 기반 재진입과 append-only 요구는 [정본:49](docs/design/agent-flow-v2-design.md:49), [정본:167](docs/design/agent-flow-v2-design.md:167)이다.

   **대안:** 승인 전에 durable state의 외부 보존 위치와 설치본 소실 시 복구 절차를 결정한다. 외부 삭제까지 INV-6가 막는다고 주장할 필요는 없지만, 해당 실패 모드를 “정확성에 무해”로 축소해서는 안 된다.

4. **medium / D1 / 제안한 AGENTS.md 문구는 보호 집합을 다시 모호하게 만들고 INV-1과도 표현이 어긋난다.**

   **주장:** D1 문안의 “브랜치 ref·reflog”만으로는 run 전용 ref/log 예외와 `info/`, `objects/info/`, `packed-refs`의 지위를 알 수 없다. 본문도 `refs/**`를 보호한다고 했다가 `refs/remotes/**`를 어느 축에도 넣지 않는다고 한다. 또한 “Decision 입력은 pin된 OID와 ledger뿐”은 INV-1의 **ledger와 policy**에서 policy를 누락하고 OID를 별도 입력처럼 만든다.

   **근거:** [추천안:20](docs/design/proposals/stage1-gaps-recommendation.md:20), [추천안:22](docs/design/proposals/stage1-gaps-recommendation.md:22), [추천안:168](docs/design/proposals/stage1-gaps-recommendation.md:168), [AGENTS.md:11](AGENTS.md:11).

   **대안:** AGENTS에는 “정본 §7.2의 보호 집합과 명시적 예외”를 참조하게 하고 집합 정의를 한 곳에 둔다. Decision 문구는 “ledger와 pin된 policy만 입력하며, git 기준 OID는 ledger fact에서 읽는다”로 고친다.

5. **high / D2 / “쓰기 거부 목록이라 Landlock으로 표현 가능”은 구현 난이도를 과소평가하는 전제다.**

   **주장·시나리오:** `[추정]` verify checkout 전체에 쓰기를 허용한 뒤 `.claude`·`.agent-flow` 등에 좁은 거부 규칙을 추가하는 방식으로 구현하면, 기대한 예외 차감이 성립하지 않을 수 있다. 기존 guard는 보호 디렉터리뿐 아니라 **symlink 이름과 target**, 아직 없는 target까지 다룬다. “최소 profile 2종”은 이 계약을 구현하는 방법의 증명이 아니다.

   **근거:** 거부 목록이라는 주장은 [추천안:83](docs/design/proposals/stage1-gaps-recommendation.md:83)에 있다. 현재 시스템의 커널 헤더는 handled 권한을 기본 거부하고 명시적 **허용** 규칙으로 연다고 설명한다([landlock.h:22](/usr/include/linux/landlock.h:22), [landlock.h:79](/usr/include/linux/landlock.h:79)). #321 guard는 writable scratch 안으로 향하는 보호 symlink까지 검사한다([test_isolation_fail_closed.py:603](references/v1@b421c977/tests/test_isolation_fail_closed.py:603)).

   **대안:** A 승인 조건에 ABI·권한 모델, 계층화 또는 파일시스템 배치 방식, rename/unlink·symlink 이름/target·미존재 경로의 실제 subprocess guard를 포함한다. seatbelt 문자열을 Landlock 규칙으로 단순 번역하는 작업으로 산정하지 않는다.

6. **medium / D2 / A는 제품 목표에는 맞지만 현재 환경·일정에서 실현 가능하다는 근거는 없다. B도 불변식 위반인 선택지는 아니다.**

   **주장:** 읽기 전용 확인 결과 현재 환경은 `git version 2.43.0`, `Python 3.13.17`이다. 요구 환경은 git ≥2.45·개발 Python 3.12다. `unshare` 실행 파일은 있지만 사용 가능 여부와 Landlock ABI는 검증하지 않았다. 커널 버전만으로 backend 사용 가능성을 확정할 수 없다.

   **근거:** 환경 요구는 [AGENTS.md:34](AGENTS.md:34), [정본:403](docs/design/agent-flow-v2-design.md:403), Landlock 미검증 상태는 [정본:523](docs/design/agent-flow-v2-design.md:523)이다. 정본 §20의 실제 1단계 종료 조건은 “INV 테스트, guard 이관”이며, `verify-done` exit 0은 §16의 일반 CI 계약이다([정본:506](docs/design/agent-flow-v2-design.md:506), [정본:399](docs/design/agent-flow-v2-design.md:399)). 이전 리뷰도 B를 명시적 단계 선택지로 인정했다([이전 리뷰 B:136](docs/reviews/stage1-gaps-r0-fable51.md:136)).

   **대안:** A를 선택하되 환경 정합화·backend capability probe·실제 reviewer smoke를 별도 산출물과 비용으로 명시한다. 일정 고정이 우선이면 B를 **중간 체크포인트**로 선택할 수 있다. 다만 B 완료를 Linux 제품의 done 경로 검증으로 보고해서는 안 된다. 실제 reviewer 2+ 호출의 예산과 실행 CI도 함께 정해야 한다.

7. **low / D3 / 1단계 i는 타당하다. 다만 ii의 “탐지 기여 0”은 증명된 사실이 아니다.**

   **주장·시나리오:** `[추정]` 추후 `require_write_enforcement` 충족 fact만 보고 차단을 없앴는데, 실제 backend가 host 설정 symlink나 실행 표면을 보호하지 못하면 기존 탐지가 잡던 변조까지 감사 기록으로만 끝난다. boolean capability 충족과 전체 격리 계약 충족은 다르다.

   **근거:** ii의 근거는 [추천안:170](docs/design/proposals/stage1-gaps-recommendation.md:170), 실행 표면의 leader 의존성은 [추천안:27](docs/design/proposals/stage1-gaps-recommendation.md:27)이다. #169의 보고된 status 상태만 승인하는 원문 guard는 [test_runner_smoke.py:700](references/v1@b421c977/tests/test_runner_smoke.py:700)이다.

   **대안:** 지금은 i를 승인한다. ii는 backend 계약 전체와 leader 독립성 검증을 충족한 별도 변경으로 판단한다. 반복 ack 비용을 줄이기 위해 1단계에서 #169·#170을 먼저 약화할 근거는 없다.

8. **high / D4 / D4가 기대는 G3는 테스트 파일만 결속해 fixture·runner 변경 우회를 남긴다.**

   **주장·시나리오:** `[추정]` RED에서 `tests/test_bug.py`의 assertion이 실패한다. GREEN에서는 그 파일을 그대로 두고 `conftest.py`의 pytest hook으로 해당 item의 실행 함수를 빈 함수로 바꾼다. non-test 파일에는 주석 한 줄을 추가한다. 동일 ID의 passed receipt, 동일 테스트 blob, non-test 변경 ≥1을 모두 만족하지만 실제 회귀는 고치지 않았다. sandbox는 이 작업이 자기 checkout 안에서 일어나는 것을 막지 않는다.

   **근거:** G3의 결속 대상은 `test_ids`가 속한 파일 blob뿐이다([추천안:47](docs/design/proposals/stage1-gaps-recommendation.md:47), [추천안:48](docs/design/proposals/stage1-gaps-recommendation.md:48)). 이전 리뷰 A는 이미 “테스트·관련 fixture·실행 설정”의 digest를 요구했지만([이전 리뷰 A:55](docs/reviews/stage1-gaps-r0-gpt61-sol.md:55)), r1은 이를 온전히 반영하지 않았다. integrity는 여전히 warn 가능하다([정본:288](docs/design/agent-flow-v2-design.md:288)).

   **대안:** test-first의 결속 단위를 테스트 실행에 관여하는 fixture·plugin·runner 설정까지 정의한다. 이 단위가 바뀌면 새 RED를 요구한다. 이는 CI 유예 여부와 독립적인 G3 승인 조건이다.

9. **medium / D4 / i가 ii보다 낫지만, “필수 CI gate가 있으면 start 거부”의 범위는 조립형 워크플로 결정 없이 고정하면 안 된다.**

   **주장·시나리오:** `[추정]` profile에는 필수 CI test가 있지만 선택한 그래프는 문서 검토나 로컬 분석만 수행한다. profile 전체를 검사하면 그 그래프도 시작하지 못한다. 반대로 node의 `requires`만 보면 필수 CI gate를 소비하는 node를 빼서 제품 완료 계약을 우회할 수 있다. 현재 “조립 호환” 선언만으로 어느 쪽인지 정해지지 않는다.

   **근거:** 모든 추천이 node `requires/produces`로 소비된다는 [추천안:6](docs/design/proposals/stage1-gaps-recommendation.md:6)과 profile 필수 gate 기반 start 거부인 [추천안:51](docs/design/proposals/stage1-gaps-recommendation.md:51)를 함께 해석해야 한다. #255의 변경 대상은 [대응표:178](docs/regression-ledger/v2-mapping.md:178)에 명시되어 있다.

   **대안:** **제품 전체의 필수 완료 계약**과 **선택한 그래프의 실행 요구사항**을 구분한다. graph 검증 후 필요한 CI capability가 없으면 start에서 거부하는 i를 선택한다. ii는 동일 실패를 worker 작업 뒤로 미룰 뿐이어서 더 좋은 대안이 아니다.

10. **high / D5 / G4의 no-lock PATH fallback은 self-import 검사만으로 gate 실행 무결성을 보장하지 못한다.**

    **주장·시나리오:** `[추정]` checkout의 프로젝트 패키지는 정상 import되지만 PATH의 `ruff`는 항상 exit 0을 내는 교체된 shim이다. 프로젝트 `__file__` 검사는 통과하고 lint gate도 통과한다. 프로젝트 import 위치와 **실제로 실행한 gate 도구의 무결성**은 별개다. Python 실행 파일 digest가 같아도 도구 모듈·site-packages 교체는 검출하지 못한다.

    **근거:** fallback과 self-import 조건은 [추천안:63](docs/design/proposals/stage1-gaps-recommendation.md:63), 기존 미pin 실행 금지는 [AGENTS.md:23](AGENTS.md:23)이다. launcher digest만으로 모듈 환경을 고정하지 못한다는 이전 지적도 남아 있다([이전 리뷰 A:75](docs/reviews/stage1-gaps-r0-gpt61-sol.md:75)).

    **대안:** 프로젝트 도구도 검증 대상 sha의 스크립트 또는 digest가 고정된 실행 환경에 결속한다. no-lock fallback을 지원하려면 도구·환경 fingerprint와 신뢰 조건을 별도로 정한다. 기존 금지의 예외를 “명확화”로 승인해서는 안 된다.

11. **medium / D5 / AGENTS 개정 문안과 G4 본문이 서로 다른 지원 범위를 약속한다. #286 ‘유지’ 표기도 부정확하다.**

    **주장·시나리오:** 개정 문안은 “프로젝트 도구는 대상 sha의 lockfile에서 provisioning”한다고 단정하지만, 본문은 no-lock PATH·명시 Poetry/custom argv를 허용하고 다른 lockfile 지원은 5단계로 미룬다. 또한 lock 없는 src-layout 프로젝트는 clean checkout에 venv가 없어 self-import가 실패할 수 있다. “처음부터 `.venv`가 없다”는 사실은 **그 환경을 준비하는 지원을 없애도 계약 유지**라는 근거가 아니다.

    **근거:** [추천안:63](docs/design/proposals/stage1-gaps-recommendation.md:63), [추천안:65](docs/design/proposals/stage1-gaps-recommendation.md:65), [추천안:67](docs/design/proposals/stage1-gaps-recommendation.md:67). #286은 venv 전용 도구 실행을 실제로 검사한다([test_python_gate_environment.py:23](references/v1@b421c977/tests/test_python_gate_environment.py:23), [같은 파일:119](references/v1@b421c977/tests/test_python_gate_environment.py:119)).

    **대안:** AGENTS에는 각 실행 경로의 신뢰 조건을 정본에서 참조하게 한다. 1단계 지원을 uv-lock 프로젝트로 제한한다면 #286을 **변경**으로 표기하고, lock 없는 프로젝트·Poetry·Node 프로젝트의 처분을 사용자 결정에 올린다. leader 환경을 pin하던 r0로 돌아가는 것은 #286의 checkout 분리를 다시 깨므로 권하지 않는다.

12. **high / D5 / G20의 “spawn한 제어기가 collect 때 기록”은 1단계 host 세션과 collect 전 장애 비용을 빠뜨린다.**

    **주장·시나리오:** 1단계 worker가 이미 실행 중인 host 세션이면 제어기가 spawn한 프로세스가 없다. `[추정]` 별도 모델 subprocess도 비용을 발생시킨 뒤 제어기가 collect 전에 죽으면 `cost.call` 자체가 누락될 수 있다. 누락 호출을 분모에서 빼면 `null`을 사용하는 것만으로 #260을 지켰다고 할 수 없고 비용 상한도 실제보다 작게 집계된다.

    **근거:** spawn 주체·collect 기록과 `every_spawned` guard는 [추천안:159](docs/design/proposals/stage1-gaps-recommendation.md:159), [추천안:160](docs/design/proposals/stage1-gaps-recommendation.md:160)에 있다. 그러나 1단계 worker에는 host 세션이 포함된다([추천안:141](docs/design/proposals/stage1-gaps-recommendation.md:141)). #260은 미관측 usage를 정상·0으로 집계하지 말라는 계약이다([대응표:179](docs/regression-ledger/v2-mapping.md:179)).

    **대안:** 모델 호출 ID와 미완료 비용 관측을 내구성 있게 남기고, 복구 시 usage 미확보를 `null`로 확정한다. 외부 host 호출의 관측 주체도 정의한다. “모델 CLI 호출”로 범위를 명확히 하는 방향은 타당하지만 기록 책임을 `spawned`에만 한정해서는 안 된다.

결정 목록에는 다음 세 가지도 추가해야 합니다.

13. **high / D1·D2 / 1단계의 무강제 worker를 프로덕트 지원 모드로 인정할 것인가.**

    **주장:** reviewer·verify용 Landlock을 당겨도 worker의 leader 쓰기 구멍은 남는다. D1은 이를 인정하면서 AGENTS에는 무쓰기를 단정하고 있다.

    **근거:** 잔여 구멍은 [추천안:35](docs/design/proposals/stage1-gaps-recommendation.md:35), worker sandbox는 3단계라는 구분은 [추천안:24](docs/design/proposals/stage1-gaps-recommendation.md:24), 단정적인 개정 문안은 [추천안:168](docs/design/proposals/stage1-gaps-recommendation.md:168)이다.

    **대안:** worker 강제를 1단계에 포함하거나, 무강제 모드를 명시적 opt-in·격리 미보장 모드로 정한다. 이는 보호 경로 사전 차단 규칙 추가로 해결할 문제가 아니다.

14. **medium / D4 / RED→GREEN 테스트 blob 불변을 전체 작업의 필수 규칙으로 할 것인가, 선택한 test-first node의 계약으로 할 것인가.**

    **주장·시나리오:** 기존 테스트가 잘못되어 테스트 자체를 고쳐야 하는 작업은 repair 경로의 blob 동일 조건을 만족할 수 없다. 새 테스트의 fixture를 조정하는 정상 작업도 RED 재제출을 요구한다. 이 선택은 유효할 수 있지만, 단순 증거 보강이 아니라 지원 가능한 작업과 비용을 바꾸는 제품 정책이다.

    **근거:** [추천안:48](docs/design/proposals/stage1-gaps-recommendation.md:48), test-first를 modifier node로 설명한 [추천안:6](docs/design/proposals/stage1-gaps-recommendation.md:6).

    **대안:** test-first node의 명시적 계약으로 두고, 테스트 수정 작업용 별도 증명 방식을 정한다. node를 생략했을 때 어떤 완료 계약이 남는지도 함께 결정한다.

15. **medium / D1·D4 / 자유 조립 그래프에서 evidence 재사용과 node 재진입의 경계를 결정해야 한다.**

    **주장·시나리오:** `[추정]` 같은 sha로 node에 다시 진입했을 때 과거 receipt를 바로 소비하도록 구현하면 새 라운드 요구를 생략할 수 있다. 반대로 attempt 증가마다 전부 재실행하면 r1의 crash 복구·캐시 의도를 잃는다. `requires/produces` 이름만 바꾸어서는 이 구분이 생기지 않는다.

    **근거:** sha 동일 시 RED 재사용은 [추천안:50](docs/design/proposals/stage1-gaps-recommendation.md:50), #3 대응은 재진입 freshness를 요구한다([대응표:159](docs/regression-ledger/v2-mapping.md:159)). 원문 guard는 backward route의 중간 artifact를 모두 무효화하고 self-loop도 새 라운드로 취급한다([test_runner_smoke.py:3399](references/v1@b421c977/tests/test_runner_smoke.py:3399), [같은 파일:4846](references/v1@b421c977/tests/test_runner_smoke.py:4846)).

    **대안:** 불변 receipt 캐시와 **현재 node invocation에서 그 receipt를 채택한 fact**를 구분한다. 재사용 키·무효화 조건·subgraph 호출 구분을 정한 뒤 #3 유지 범위를 확정한다.

| 결정 | 판정 | 승인 조건 |
|---|---|---|
| D1 b′ | **수정 후 승인** | 현재 ref 기반 탐지의 한계, status 기록 경계, state 소실 복구, AGENTS 보호 집합 정정 |
| D2 A | **수정 후 승인** | Landlock 구현 방식·실제 guard·환경 정합화·실제 reviewer 비용과 CI 명시 |
| D3 i | **추천 승인** | ii는 전체 격리 계약 검증 후 별도 결정 |
| D4 i | **수정 후 승인** | G3 fixture·runner 결속 보완, 필수 CI 계약과 그래프 실행 요구의 범위 결정 |
| D5 | **수정 후 승인** | pin 예외를 정책 변경으로 명시, 지원 환경 정리, host·장애 비용 누락 방지 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/stage1-gaps-recommendation.md (r1)의 "## 결정 필요" 절 D1–D5와, 각 결정이 기대는 본문 추천(G2·G3·G4·G6·G7·G20 등). 이 추천은 사용자가 그대로 승인할 예정이므로, 승인되면 무엇이 깨지는지를 찾는 것이 목적이다.
근거: docs/design/agent-flow-v2-design.md(정본), docs/regression-ledger/v2-mapping.md, docs/reviews/stage1-gaps-r0-*.md(이전 리뷰), references/v1@b421c977/ (원장 ledger.md·guards-index.md·tests/·AGENTS.md; 읽기 전용, 실행·import 금지), /home/user/agentFlow/AGENTS.md.
사용자 목표: 프로덕트 수준 하네스, LangGraph식 자유 조립 워크플로(§10 이후 개정). 추천이 이 방향을 막는지도 본다.

각 D마다:
1. 추천 옵션이 원장 계약(#N)·불변식 INV-1~6·AGENTS.md "하지 않을 것"을 위반하거나 새 구멍을 여는가. 구체적 공격 시나리오(입력·상태 → 잘못된 결과)로.
2. 기각된 옵션이 실제로는 더 나은가. 추천 근거가 사실과 맞는가(파일:줄로 확인).
3. 1단계 범위·비용·일정 측면에서 추천이 실현 가능한가(예: D2-A Landlock 1단계 포함의 실제 난이도, 컨테이너 git 2.43 < 요구 2.45 같은 환경 사실 포함).
4. AGENTS.md 개정 문안(D1·D5)이 다른 조항과 모순되거나 해석 여지가 있는가.
5. 결정 목록에서 빠진, 사용자가 정해야 할 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / D번호 / 주장 / 근거(파일:줄) / 대안`. 추정은 `[추정]`. 마지막에 D별 판정 표(추천 승인 / 수정 후 승인 / 다른 옵션 권고). 근거 없는 일반론 금지.
```
