# 1단계 공백 추천안 r0 적대적 리뷰 — GPT-6.1-sol (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/stage1-gaps-recommendation.md` r0. 처분은 r1 끝의 "리뷰 지적 처분표".

현재안은 **G2·G3·G4·G6·G7·G11을 수정한 뒤 채택**해야 합니다. 특히 G2의 시간창 기반 귀속은 정상 사용자 활동을 차단하면서도 worker 위장을 확실히 막지 못합니다.

파일만 읽었으며 수정·실행하지 않았습니다. 아래 공격 경로는 실행 검증하지 않은 경우 `[추정]`으로 표시했습니다.

1. **high / G2 / worker 턴 중 정상 pull을 영구 차단하는 것은 원장 #89 유지가 아니다.**

   **주장:** 사용자 pull이 worker 턴과 겹치면, 같은 브랜치·조상·reflog 조건을 만족해도 worker 귀속으로 차단한다. 여기에 HEAD drift 승인 금지를 결합하면 사용자가 정상적으로 작업했는데도 run을 재개할 출구가 불명확하다. “오탐은 안전 쪽”이라는 설명으로 기존 가용성 계약을 유지했다고 할 수 없다.

   **근거:** [추천안:14–21](docs/design/proposals/stage1-gaps-recommendation.md:14)은 턴 중 변화 차단과 HEAD 승인 불가를 함께 요구한다. 반면 [원장:87](references/v1@b421c977/regression-ledger/ledger.md:87)은 “pull 같은 정상적인 leader 변화로 워커가 멈추면 안 된다”고 명시한다. 원문 guard도 정상 ff 뒤 **worker 쓰기가 계속 허용됨**을 검사한다([test_host_write_boundary.py:2088](references/v1@b421c977/tests/test_host_write_boundary.py:2088)).

   **대안:** 시간 겹침을 행위자 증거로 쓰는 규칙은 기각한다. worker 무쓰기는 OS sandbox로 강제하고 정상 사용자 ff는 허용한다. 이를 구현하지 못한다면 #89를 **변경**한다고 명시하고, 재시작·보존 계약까지 제시해야 한다.

2. **high / G2 / 제안한 tripwire가 task worker에서는 작동하지 않는다.**

   **주장:** `[추정]` N=1·enforcement 없음에서 worker가 변수로 leader 경로를 구해 정상 ff를 실행하면, 경로 리터럴 사전 차단을 피하고 기존 PostToolUse tripwire도 건너뛸 수 있다. 뒤늦은 관측에서는 3조건을 만족하므로 사용자 ff로 오인할 수 있다.

   **근거:** [정본:222](docs/design/agent-flow-v2-design.md:222)은 task worker를 의도적으로 **unbound**로 둔다. 기존 tripwire는 binding이 없으면 즉시 성공 종료한다([worktree-tripwire.py:60–66](references/v1@b421c977/hooks/worktree-tripwire.py:60)). [정본:228](docs/design/agent-flow-v2-design.md:228)의 기본 enforcement 요구는 N>1에만 적용된다. 그런데 [추천안:16](docs/design/proposals/stage1-gaps-recommendation.md:16)은 “턴 안에서 tripwire가 본 변화”에 의존한다.

   **대안:** G12의 N=1 경계를 1단계 선행 조건으로 올린다. N과 무관하게 worker·verify의 leader 쓰기를 sandbox에서 거부한다. 제어기 관측은 별도로 구현하되, 사전 차단 규칙 추가나 lifecycle 면제 확대로 해결하지 않는다.

3. **high / G2 / reflog와 턴 기록은 사용자 신원을 증명하지 못한다.**

   **주장:** `[추정]` leader에 쓸 권한이 있는 worker는 leader cwd에서 ff를 수행해 실제 leader reflog를 남기거나 reflog 자체를 조작할 수 있다. 같은 브랜치·조상·reflog는 Git 이동 형태를 설명하지만 실행자가 사용자라는 증거는 아니다. 턴 시작 역시 신뢰 경계가 불충분하다.

   **근거:** [추천안:13–16](docs/design/proposals/stage1-gaps-recommendation.md:13)은 3조건을 사용자 귀속으로 해석한다. 기존 guard는 reflog **부재**를 검사할 뿐, 악성 실행자의 정상 reflog 생성·위조를 검사하지 않는다([test_worktree_isolation.py:1525](references/v1@b421c977/tests/test_worktree_isolation.py:1525)). [정본:263](docs/design/agent-flow-v2-design.md:263)은 첫 spool 또는 transcript 이벤트 뒤에야 `worker.turn_started`를 기록하고, spool은 [정본:209](docs/design/agent-flow-v2-design.md:209)에서 untrusted다.

   **대안:** 3조건의 의미를 “허용할 HEAD 이동 형태”로 한정한다. 사용자 인증이라고 부르지 않는다. worker 권한은 spawn 전부터 하위 프로세스 종료까지 leader working tree·gitdir·reflog 쓰기를 막고, guard에 **동적 경로 ff·직접 reflog 쓰기·첫 이벤트 이전 실행**을 추가한다.

4. **high / G2 / base OID pin만으로 leader 독립성이 성립하지 않는다.**

   **주장:** `[추정]` 사용자가 leader 설치본의 hook·launcher·runtime을 바꾸면, base OID가 같아도 이후 관측·실행 동작이 달라질 수 있다. install 차단은 임의 파일 변경까지 차단하지 않는다. 따라서 “모든 기준은 pin한 OID”라는 독립성 주장은 현재 설계보다 강하다.

   **근거:** [추천안:12](docs/design/proposals/stage1-gaps-recommendation.md:12)은 leader 독립성을 선언한다. 그러나 [정본:359](docs/design/agent-flow-v2-design.md:359)는 hook·launcher가 leader 설치본에서 실행된다고 명시하고, [정본:390](docs/design/agent-flow-v2-design.md:390)은 이 런타임 고정을 install 차단에 의존시킨다. gate 환경도 leader 설정과 실행 checkout을 분리해야 한다는 기존 guard가 있다([test_python_gate_environment.py:105](references/v1@b421c977/tests/test_python_gate_environment.py:105)).

   **대안:** 실행하는 kit 코드·hook·launcher를 검증된 불변 설치 경로로 고정하고, profile의 실제 resolved 내용도 run bundle에 보존한다. 독립성 guard는 HEAD 변경뿐 아니라 **leader 설치본·profile·venv 변경**에도 적용한다. 설치 경로가 바뀌면 관측 fact를 남겨 차단하며 `next()`가 직접 검사하지 않게 한다.

5. **medium / G2 / “leader refs 무쓰기”와 공유 Git metadata 쓰기의 범위가 충돌한다.**

   **주장:** leader snapshot의 `refs/` 전체를 보호 대상으로 해석하면 정상 task commit도 위반이다. 반대로 leader branch만 뜻한다면 현재 문구와 전체 refs digest가 과도하다. 무쓰기 대상과 감시 대상이 정의되지 않았다.

   **근거:** [추천안:11](docs/design/proposals/stage1-gaps-recommendation.md:11)은 leader refs 무쓰기를 요구하지만, [정본:229](docs/design/agent-flow-v2-design.md:229)은 공유 common dir의 task 전용 ref·log 쓰기를 허용한다. [정본:230](docs/design/agent-flow-v2-design.md:230)은 leader snapshot에 `refs/` digest를 추가한다.

   **대안:** 보호할 leader HEAD·index·branch refs·config·hooks와, 허용할 task refs·objects를 명시적으로 구분한다. guard도 공유 refs 전체 동일성이 아니라 **보호 집합 불변 + 허용 집합 밖 쓰기 거부**를 검사한다.

6. **high / G3 / 같은 테스트 ID의 RED→GREEN만으로는 test-first 증명이 되지 않는다.**

   **주장:** `[추정]` RED 커밋에 `test_bug: assert False`, GREEN 커밋에 같은 ID의 `assert True`를 넣으면 추천안 조건을 만족한다. “테스트만 추가한 커밋”도 worker 설명이 아니라 diff로 검증해야 한다. 테스트 본문·fixture·runner 설정의 결속이 빠졌다.

   **근거:** [추천안:25](docs/design/proposals/stage1-gaps-recommendation.md:25)은 새 ID 실패와 이후 같은 ID 통과만 요구한다. [정본:288](docs/design/agent-flow-v2-design.md:288)의 assert 약화 검사는 `warn`일 수 있으며, 예시 policy도 `integrity: warn`이다([정본:315](docs/design/agent-flow-v2-design.md:315)). 기존 RED reference guard는 동일 regression뿐 아니라 **entry code baseline** 결속도 검사한다([test_test_evidence_gate.py:394](references/v1@b421c977/tests/test_test_evidence_gate.py:394)).

   **대안:** 제어기가 승인한 test-only diff를 base에 적용해 RED를 실행하고, GREEN에서 같은 테스트·관련 fixture·실행 설정의 digest를 요구한다. 변경되면 RED 증거를 무효화한다. 단순 경고로 이 결속 실패를 통과시키지 않는다.

7. **medium / G3 / 기존 실패 테스트를 고치는 bugfix가 RED 증거를 만들 수 없다.**

   **주장:** 이미 존재하는 테스트가 실패하는 버그 수정은 “부모 커밋에 해당 테스트 부재” 조건을 만족할 수 없다. 기존 계약보다 좁은 조건인데 유지·변경 구분이 없다.

   **근거:** [추천안:25](docs/design/proposals/stage1-gaps-recommendation.md:25)의 신규 ID 조건과 달리, 기존 guard는 관측된 기존 테스트 실패를 RED로 인정한다([test_test_evidence_gate.py:150](references/v1@b421c977/tests/test_test_evidence_gate.py:150)). [대응표:138](docs/regression-ledger/v2-mapping.md:138)은 #326 변경을 기록하지만, 기존 테스트 배제까지 설명하지 않는다.

   **대안:** 신규 regression 추가와 기존 regression 복구를 나눈다. 후자는 pin된 entry baseline에서 동일 테스트의 실패, 수정 sha에서 동일 테스트의 성공을 인정한다. 두 경우 모두 실행은 제어기가 관측한다.

8. **high / G3 / CI 유예 조건에서 기존 금지 조건과 CI 증거의 결속이 빠졌다.**

   **주장:** 추천안에는 implement 범위 제한, 이미 관측된 실패가 있는 경우의 유예 금지, 로컬 필수 gate가 섞인 경우의 유예 금지가 없다. “CI 결과 fact”만으로는 다른 sha·다른 check의 성공 재사용도 배제하지 못한다.

   **근거:** [추천안:25](docs/design/proposals/stage1-gaps-recommendation.md:25)은 세 가지 긍정 조건만 적는다. 원문 guard는 로컬 필수 gate가 섞인 경우 유예를 거부하고([test_test_evidence_gate.py:349](references/v1@b421c977/tests/test_test_evidence_gate.py:349)), implement-fix 및 이미 실패한 실행도 제외한다([같은 파일:369](references/v1@b421c977/tests/test_test_evidence_gate.py:369)). [AGENTS.md:15](AGENTS.md:15)의 INV-5는 대상 sha가 다른 evidence 사용을 금지한다.

   **대안:** 원문 예외 조건을 전부 보존하고, CI fact에 repository·대상 commit sha·필수 check identity·관측 출처를 결속한다. RED sha는 별도 이력 증거로 연결하고 GREEN sha의 통과 증거로 대체 사용하지 않는다.

9. **high / G4 / launcher 파일 digest는 실제 toolchain pin이 아니다.**

   **주장:** `[추정]` `python -m pytest`는 Python 실행 파일이 그대로여도 site-packages가 바뀌면 동작이 달라진다. `uv run --locked` 역시 uv 파일 digest만으로 선택된 Python·설치된 의존성·추가 실행 파일을 고정하지 못한다. “kit가 가져오는 파일만 pin”으로 금지를 좁히면 이 공백이 허용된다.

   **근거:** [추천안:28](docs/design/proposals/stage1-gaps-recommendation.md:28)은 resolved 경로와 파일 digest만 기록한다. 기존 선택 계약은 실제로 `uv run --locked python -m <tool>`과 프로젝트 venv 모듈을 실행한다([test_python_gate_environment.py:23](references/v1@b421c977/tests/test_python_gate_environment.py:23), [같은 파일:51](references/v1@b421c977/tests/test_python_gate_environment.py:51)). [AGENTS.md:23](AGENTS.md:23)은 gate·hook 경로의 미pin 실행을 금지한다.

   **대안:** PATH는 시작 시 후보 발견에만 사용한다. 실행은 읽기 전용으로 고정한 runtime·의존성 환경에서 수행하고 그 환경 digest를 기록한다. 프로젝트 스크립트는 검증 대상 sha에 결속한다. kit 소유 여부를 실행 무결성의 경계로 삼지 않는다.

10. **high / G4 / start에서 한 번 고르는 환경은 미래 verify checkout의 환경과 다를 수 있다.**

    **주장:** `[추정]` start의 leader venv를 pin하면 이후 task·임시 verify checkout이 그 환경을 빌려 쓰게 된다. 반대로 새 checkout의 venv를 쓰면 start에서 기록한 절대 경로와 맞지 않는다. run 중 lockfile 변경의 처리도 빠졌다. 또한 live digest 차이를 곧바로 Decision에 반영하면 INV-1을 위반한다.

    **근거:** [추천안:28](docs/design/proposals/stage1-gaps-recommendation.md:28)은 start 1회 해석을 요구한다. 그러나 [정본:284](docs/design/agent-flow-v2-design.md:284)은 각 sha의 clean checkout에서 verify한다. #286 guard는 leader의 `uv.lock`이 checkout 환경 선택에 영향을 주면 안 된다고 명시한다([test_python_gate_environment.py:109–125](references/v1@b421c977/tests/test_python_gate_environment.py:109)). [정본:162](docs/design/agent-flow-v2-design.md:162)은 외부 상태를 fact로 기록한 뒤 `next()`가 읽도록 한다.

    **대안:** start에서는 환경 선택 규칙과 허용 정책을 pin한다. 제어기가 검증할 sha의 lockfile로 불변 환경을 준비하고, 실제 toolchain digest·검증 결과를 ledger fact로 기록한다. lock 변경을 허용하지 않는 정책이라면 명시적으로 차단한다. drift 검사·RED 실행 모두 `next()` 밖에서 수행한다.

11. **high / G6 / Linux에서 1단계 done을 성립시킬 sandbox 구현이 범위에 없다.**

    **주장:** launcher 계약을 1단계로 옮기는 것만으로는 독립 reviewer 두 명을 실행할 수 없다. Linux sandbox가 없으면 reviewer를 거부해야 하므로 done 경로가 계속 막힌다. 테스트에서 sandbox를 대체하면 제품 경로를 증명하지 못한다.

    **근거:** [추천안:34](docs/design/proposals/stage1-gaps-recommendation.md:34)은 sandbox 없는 reviewer 금지와 1단계 done을 함께 요구한다. [정본:403](docs/design/agent-flow-v2-design.md:403)은 Linux·Landlock을 기본 환경으로 두지만, [정본:508](docs/design/agent-flow-v2-design.md:508)은 sandbox ref 허용 집합·worker launcher를 3단계에 둔다. 기존 guard는 Linux backend 부재 시 launchable reviewer가 **빈 목록**이어야 한다고 검사한다([test_practical_run_findings.py:200](references/v1@b421c977/tests/test_practical_run_findings.py:200)).

    **대안:** reviewer 읽기 전용 sandbox와 verify용 쓰기 제한 sandbox를 1단계 산출물에 명시한다. 실제 Linux backend로 2+ reviewer·verify·done 경로를 검증하고, task 병렬 확장만 3단계에 남긴다.

12. **medium / G7 / status 쓰기 0과 모든 CLI의 cost.call 기록이 충돌한다.**

    **주장:** status를 무쓰기 guard로 고정하면서 모든 CLI 호출이 cost ledger를 남기도록 요구하면 둘을 동시에 만족할 수 없다. cost 기록을 위해 손상 ledger를 열어야 한다면 복구용 status까지 실패할 수 있다.

    **근거:** [추천안:37](docs/design/proposals/stage1-gaps-recommendation.md:37)은 “status는 쓰기 0”이라고 한다. [AGENTS.md:29](AGENTS.md:29)와 [정본:410](docs/design/agent-flow-v2-design.md:410)은 모든 CLI 호출에 cost ledger 기록을 요구한다. 무쓰기 status 자체는 유지 계약이다([대응표:337](docs/regression-ledger/v2-mapping.md:337)).

    **대안:** 비용 기록 경계를 정본에서 먼저 정한다. status 자체는 무쓰기·모델 호출 없음으로 유지하고, 호출 계측이 필요하면 외부 wrapper가 별도 계측 경로에 기록한다. 이 경우에도 모든 CLI 비용 기록 요구와 single-writer 규칙을 함께 정정해야 한다.

13. **medium / G11 / stale base를 pin하면 stale 기준선 문제가 그대로 고정된다.**

    **주장:** pin은 재현성을 주지만 기준선의 적절성을 보장하지 않는다. `[추정]` 로컬 base=A, 실제 upstream=B이고 재사용 checkout이 B 위의 작업 F를 담으면, A를 pin한 리뷰는 이미 upstream에 통합된 B까지 작업 변경으로 보여준다.

    **근거:** [추천안:49](docs/design/proposals/stage1-gaps-recommendation.md:49)은 merge-base 계산을 전부 제거한다. [정본:220](docs/design/agent-flow-v2-design.md:220)은 기존 checkout 재사용을 허용한다. #208 guard는 upstream에 이미 통합된 변경을 제외하고([test_review_input_snapshot.py:317](references/v1@b421c977/tests/test_review_input_snapshot.py:317)), 선언 branch의 실제 upstream을 따르도록 요구한다([같은 파일:350](references/v1@b421c977/tests/test_review_input_snapshot.py:350)). 대응표는 이 계약을 **변경**으로 분류한다([대응표:228](docs/regression-ledger/v2-mapping.md:228)).

    **대안:** 시작 또는 기존 checkout 채택 시점에 v1 후보 선택 규칙으로 review baseline을 결정한 뒤 OID와 선택 근거를 pin한다. 이후 리뷰에서는 live ref 재해석 없이 pin만 사용한다. 새로 만드는 task의 `base_oid..HEAD`는 그대로 유지할 수 있다.

현재 추천 문구에서 **세 번째 명령 사전 차단 규칙이나 lifecycle 면제 확대를 직접 요구하는 부분은 확인되지 않았습니다.** G2 보완을 명령별 탐지표나 새 복구 동사 면제로 해결하면 [AGENTS.md:20–21](AGENTS.md:20)과 충돌합니다. 위 대안은 OS 권한 강제와 제어기 관측으로 해결하는 방향입니다.

| G | 판정 | 이유·채택 조건 |
|---|---|---|
| G2 | 수정 후 채택 | 무쓰기 재정의는 타당. 시간창 귀속 기각, N=1 강제·실행 자산 독립성·보호 refs 범위 필요 |
| G3 | 수정 후 채택 | 테스트 내용·baseline 결속, 기존 실패 테스트 경로, CI 유예 제외 조건 필요 |
| G4 | 수정 후 채택 | launcher를 넘어 실제 환경 고정, checkout별 환경 선택, ledger 관측 경계 필요 |
| G5 | 채택 | 필수 unavailable 차단·선택 unavailable 무영향은 [원장 #382](references/v1@b421c977/regression-ledger/ledger.md:421)과 일치. timeout은 원장의 `error` 분류 유지 |
| G6 | 수정 후 채택 | launcher와 함께 실제 Linux reviewer·verify sandbox를 1단계에 포함 |
| G7 | 수정 후 채택 | 읽기 전용 안내는 [원장 #80](references/v1@b421c977/regression-ledger/ledger.md:190)과 일치. 비용 기록 경계 정리 필요 |
| G8 | 채택 | 시작 시 선택 후 고정은 타당. [원장 #236](references/v1@b421c977/regression-ledger/ledger.md:217)의 root 분리·다중 profile group 계약까지 보존 |
| G9 | 채택 | 같은 launcher alias와 MANAGED·digest 동시 등록은 [정본 §6](docs/design/agent-flow-v2-design.md:191)에 부합 |
| G10 | 채택 | [원장 #329](references/v1@b421c977/regression-ledger/ledger.md:318)의 후보 버전 검사·진단·실제 3.11 smoke·required CI 연결도 유지 |
| G11 | 수정 후 채택 | 적절한 baseline을 먼저 선택하고 pin해야 함 |
| G15 | 채택 | [원장 #300](references/v1@b421c977/regression-ledger/ledger.md:252)의 모든 profile 계열 거부와 배포 YAML CI 검사를 포함 |
| G17 | 채택 | integration 생성·claim의 1단계 이동은 [정본 §6·§20](docs/design/agent-flow-v2-design.md:195)의 불일치를 해소. 생성 시 [#323 원자적 manifest 계약](references/v1@b421c977/regression-ledger/ledger.md:312)도 적용 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/stage1-gaps-recommendation.md (설계 공백 G2–G11·G15·G17 처분 추천안).
근거: docs/design/agent-flow-v2-design.md (정본, 특히 §4–§9·§13·§18.2·§20), docs/regression-ledger/v2-mapping.md, references/v1@b421c977/regression-ledger/ledger.md·guards-index.md·tests/, references/v1@b421c977/AGENTS.md, /home/user/agentFlow/AGENTS.md.

공격할 것:
1. 각 추천이 회귀 원장 계약을 위반하거나 새 구멍을 여는가(특히 G2 INV-3′: worker가 leader 변화를 사용자 ff로 위장하는 경로, 사용자 동시 활동 오탐, 3조건 판정의 우회, reflog 위조, run이 leader에 실제로 의존하는 숨은 지점).
2. AGENTS.md "하지 않을 것"(사전 차단 3번째 규칙, lifecycle 면제 확장, 자기 신고 증거, 미pin 실행 등)과 충돌하는가.
3. INV-1(next는 ledger·policy만 읽음)·INV-2 결정성과 충돌하는가(G4 toolchain drift, G3 RED 관측 등).
4. 더 단순하거나 더 안전한 대안이 있는가. 있으면 구체적으로.
5. 추천이 빠뜨린 차단 공백.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / G번호 / 주장 / 근거(파일:줄 인용) / 대안`. 추정은 `[추정]`. 마지막에 G별 판정 표(채택 / 수정 후 채택 / 기각). 근거 없는 일반론 금지.
```
