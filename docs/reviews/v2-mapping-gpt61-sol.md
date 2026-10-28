# 회귀 원장 대응표 교차 리뷰 — GPT-6.1-sol (reasoning medium)

입력: `docs/regression-ledger/v2-mapping.md`·설계 §18 (커밋 e802bf3), 원장·guards-index·AGENTS.md. Codex CLI 0.164.0 `exec --sandbox read-only`. 프롬프트는 아래 원문 뒤에 첨부. 13건 모두 반영(대응표 비고 `Codex 리뷰 #N`, 설계 §18.2 G1·G2·G3·G15–G18).

## 원문

HEAD `e802bf3` 기준으로 **13건**을 찾았습니다. JSONL의 275개 고유 번호와 처분 집계는 일치하지만, 계약을 부분별로 나누지 않아 회귀가 빠지는 곳이 있습니다. 파일은 수정하지 않았고, 참조 코드는 실행하지 않았습니다.

1. **high / 원장 #5 / DDD 승인 방어까지 `v1잔류`로 넘기면 안 됩니다.**

   **주장:** YAML phase·marker 구현과 “DDD 필수 내용 누락·service-layer 우회 시 승인 금지”라는 계약은 분리해야 합니다. 후자는 v2 architecture 라우팅·리뷰에도 걸립니다.

   **근거:** [대응표:160](docs/regression-ledger/v2-mapping.md:160)은 전체를 6단계 `v1잔류`로 분류하지만, [설계:317](docs/design/agent-flow-v2-design.md:317)은 기존 profile 기반 필수 skill 라우팅을 유지합니다. [원장:154](references/v1@b421c977/regression-ledger/ledger.md:154)의 계약은 승인 방어이며, 원문 guard도 누락 문서에 대해 `verdict: blocked`와 전이 정지를 단언합니다([guard:3477](references/v1@b421c977/tests/test_runner_smoke.py:3477)).

   **제안:** DDD 승인 방어는 `유지`, 해당 architecture 표면 도입 시점의 guard로 분리하십시오. v1 phase·marker 표현만 잔류시키십시오.

2. **medium / 원장 #243 / publication 전체를 v1 전용으로 보는 처분은 G14와 맞지 않습니다.**

   **주장:** v2가 사용하는 pre-merge 증명에는 ACK 존중·새 댓글 재차단 계약도 따라와야 합니다.

   **근거:** [대응표:347](docs/regression-ledger/v2-mapping.md:347)은 #243을 6단계 `v1잔류`로 둡니다. 그러나 [설계:245](docs/design/agent-flow-v2-design.md:245)는 기존 push-watch 사용을 명시하고, [G14:480](docs/design/agent-flow-v2-design.md:480)은 `on_done`에 pre-merge 증명을 요구합니다. [원장:55](references/v1@b421c977/regression-ledger/ledger.md:55)는 그 관측의 피드백 처리와 무쓰기·무lease 계약입니다.

   **제안:** v2 pre-merge 관측에 해당하는 부분은 3단계 `유지`로 분리하십시오. **[추정]** 실제 재사용 범위가 문서에 없어 ACK 누락이 구현에서도 발생하는지는 확인할 수 없습니다. 재사용 범위를 먼저 명시해야 합니다.

3. **high / 원장 #224 / run pin 검증을 5단계까지 미루면 1단계 재개·승인 경로가 보호되지 않습니다.**

   **주장:** composition registry 도입 시점과 run 정의 pin 계약의 첫 적용 시점을 혼동했습니다.

   **근거:** [대응표:336](docs/regression-ledger/v2-mapping.md:336)은 5단계입니다. 반면 [설계:157](docs/design/agent-flow-v2-design.md:157)은 이미 bundle 불일치를 `blocked(bundle_invalid)`로 처리하고 새 승인을 금지하며, [설계:197](docs/design/agent-flow-v2-design.md:197)의 `continue --approve`는 1단계 표면입니다. [원장:130](references/v1@b421c977/regression-ledger/ledger.md:130)과 [guard:433](references/v1@b421c977/tests/test_t6_run_pin.py:433)은 무효 pin에서 승인·상태 변경을 막습니다.

   **제안:** pin 사본 재개, 최신 정의 fallback 금지, 무효 pin 승인 금지를 **1단계 guard**로 옮기십시오.

4. **high / 원장 #38·#178 / 진입점 일치와 재작업 상한은 composition validator 이전부터 필요합니다.**

   **주장:** `graph-invariant`라는 표시가 기존 CLI·상태기계 계약의 검증을 지연시킵니다.

   **근거:** [대응표:201](docs/regression-ledger/v2-mapping.md:201)·[204](docs/regression-ledger/v2-mapping.md:204)는 둘 다 5단계입니다. 그러나 [설계:196](docs/design/agent-flow-v2-design.md:196)의 status·continue·next와 [설계:287](docs/design/agent-flow-v2-design.md:287)의 review cap은 이미 core 계약입니다. [원장:35](references/v1@b421c977/regression-ledger/ledger.md:35)는 진입점별 동일 판정, [원장:36](references/v1@b421c977/regression-ledger/ledger.md:36)은 rejection collector 상한을 요구합니다.

   **제안:** 1단계에서 같은 ledger의 진입점별 판정 일치와 cap 도달 시 blocked를 검증하고, 임의 composition 그래프 검증만 5단계에 남기십시오.

5. **high / 원장 #6·#126·#142·#153·#161·#323 / integration worktree 생성 안전 계약이 3단계로 밀렸습니다.**

   **주장:** task worktree·병렬화가 없어도 1단계 integration claim을 만들 때 생성 경로·조회·manifest 계약이 필요합니다.

   **근거:** [설계:503](docs/design/agent-flow-v2-design.md:503)은 1단계부터 integration ws에 claim을 둡니다. [설계:195](docs/design/agent-flow-v2-design.md:195)는 start가 integration ws를 생성한다고 명시합니다. 그런데 대응표의 [#161:67](docs/regression-ledger/v2-mapping.md:67)·[#323:77](docs/regression-ledger/v2-mapping.md:77) 등을 3단계로 둡니다. [원장:283](references/v1@b421c977/regression-ledger/ledger.md:283)은 symlink/shared-write 거부, [원장:312](references/v1@b421c977/regression-ledger/ledger.md:312)는 manifest 게시 실패 시 기존 ownership·base 보존을 요구합니다.

   **제안:** integration 생성에 적용되는 guard는 1단계로 분리하십시오. task별 생성·병렬성·정리 확장만 3단계로 남겨야 합니다.

6. **high / 원장 #197·#321·#406 / 검증·리뷰 sandbox 계약도 뒤 단계로 미뤄져 있습니다.**

   **주장:** sandbox는 worker 병렬 실행만의 기능이 아닙니다. 1단계 verify가 프로젝트 코드를 실행할 때부터 필요합니다.

   **근거:** [설계:284](docs/design/agent-flow-v2-design.md:284)는 제어기 verify도 worker와 같은 sandbox 안에서 실행하도록 합니다. 그러나 [대응표:99](docs/regression-ledger/v2-mapping.md:99)의 host 설정 보호는 3단계, [대응표:216](docs/regression-ledger/v2-mapping.md:216)의 sandbox 없는 reviewer 불가 계약은 5단계입니다. [원장:310](references/v1@b421c977/regression-ledger/ledger.md:310)은 symlink 이름과 target 양쪽 보호를, [원장:437](references/v1@b421c977/regression-ledger/ledger.md:437)은 sandbox 없을 때 reviewer launch 불가를 요구합니다.

   **제안:** verify 실행 보호는 1단계로 옮기십시오. G6에서 reviewer를 1단계에 포함한다면 reviewer capability 거부 guard도 함께 포함해야 합니다.

7. **high / 원장 #300·§18.2 G15 / profile YAML 계약이 composition 공백으로 축소됐습니다.**

   **주장:** G15의 “5단계 차단”은 대응표 자체의 1단계 처분과 충돌하며, 원래 보호 대상인 profile·local override·tripwire 선언을 빠뜨립니다.

   **근거:** [대응표:185](docs/regression-ledger/v2-mapping.md:185)는 #300을 1단계로 둡니다. [G15:481](docs/design/agent-flow-v2-design.md:481)은 composition·skill manifest만 다루며 5단계입니다. [원장:252](references/v1@b421c977/regression-ledger/ledger.md:252)는 설치·배포 profile, capability, `.local.yaml`, leader tripwire 선언 모두의 중복·비문자열·merge 키 거부를 요구합니다.

   **제안:** 기존 profile 계열 검증은 1단계 차단으로 명시하고, composition·manifest 확장을 별도의 5단계 항목으로 나누십시오.

8. **medium / 원장 #142 / summary가 base의 의미를 “고정 커밋”으로 약화했습니다.**

   **주장:** “merge-base 커밋”과 “임의의 불변 OID”는 같은 계약이 아닙니다.

   **근거:** [원장:94](references/v1@b421c977/regression-ledger/ledger.md:94)는 base 앵커를 **merge-base 커밋**으로 규정합니다. [대응표:62](docs/regression-ledger/v2-mapping.md:62)는 이를 “base는 고정 커밋”으로 요약하고 `유지`로 둡니다. [설계:222](docs/design/agent-flow-v2-design.md:222)는 task base를 생성 시 integration HEAD로 바꿉니다.

   **제안:** 복사 안전성은 `유지`, base 선택 의미는 `변경`으로 분리하고 integration HEAD를 사용하는 이유와 guard를 명시하십시오.

9. **medium / 원장 #222 / 승인 밖 행동 변경에 대한 사전 승인 계약이 summary에서 빠졌습니다.**

   **주장:** 구현 금지 방식만 남기고, 승인 범위 통제의 실제 요구를 누락했습니다.

   **근거:** [원장:61](references/v1@b421c977/regression-ledger/ledger.md:61)은 새 거부·호환성 축소·API/schema 변화 같은 승인 밖 행동 변경을 사전 사용자 승인 대상으로 둡니다. [대응표:122](docs/regression-ledger/v2-mapping.md:122)의 summary와 guard에는 두 pre-block 유지와 lint 판정만 남아 있습니다.

   **제안:** 사전 승인 요구를 summary에 복원하고, 이를 적용할 v2 plan/spec 승인 경로를 별도로 대응시키십시오. shell 차단 규칙을 추가해서 구현해서는 안 됩니다.

10. **high / 원장 #255·§18.2 G3 / 제한적인 CI 유예를 done 조건 제외로 넓혔습니다.**

    **주장:** `ci_only` 선언만으로 v2 done에서 제외하는 제안은 원장 계약을 보존하지 않습니다.

    **근거:** [G3:469](docs/design/agent-flow-v2-design.md:469)는 CI 전용 gate를 done에서 제외·표시하도록 합니다. [원장:168](references/v1@b421c977/regression-ledger/ledger.md:168)의 유예는 behavior-preserving implement, 구체적 regression test, 필수 CI check라는 조건에 한정됩니다. 원문 guard는 implement-fix·이미 실패한 실행에 유예를 거부합니다([guard:369](references/v1@b421c977/tests/test_test_evidence_gate.py:369)). [대응표:178](docs/regression-ledger/v2-mapping.md:178)는 이 계약을 `유지`로 선언하면서 5단계로 미룹니다.

    **제안:** 로컬 실행 유예와 최종 완료 충족을 분리하십시오. 유예 조건을 보존하고, 필요한 CI 증거가 없으면 done으로 전이하지 않도록 1단계에 고정해야 합니다.

11. **high / 원장 #326·§18.2 G3 / “실패 관측 → RED”에는 빠진 인정 조건이 있습니다.**

    **주장:** 제어기 재실행으로 관측 주체를 바꾸더라도 signal·timeout·실행 실패와 테스트 RED를 구분하고, 같은 회귀 테스트·기준선에 결속해야 합니다.

    **근거:** [G3:469](docs/design/agent-flow-v2-design.md:469)는 실패 관측 후 `result=red`만 제안합니다. [원장:315](references/v1@b421c977/regression-ledger/ledger.md:315)는 정확한 argv·실행 전 baseline을 요구하고 signal 종료는 RED가 아니라고 명시합니다. [guard:260](references/v1@b421c977/tests/test_command_runner.py:260)은 signal의 `exit_code=None`과 실패 증거 불인정을 확인합니다. 같은 테스트·baseline 조건도 [guard:394](references/v1@b421c977/tests/test_test_evidence_gate.py:394)에 있습니다.

    **제안:** RED 인정 스키마에 정상 종료 여부, 실제 exit, 테스트 식별자, baseline, run/task/attempt 결속을 명시하고 각각 거부 guard를 추가하십시오.

12. **high / 원장 #326·§6·§8.2·G1 / spool 정정 뒤에도 Codex bridge의 인증·귀속 경로가 해소되지 않았습니다.**

    **주장:** G1을 해결로 닫기에는 `run-command` bridge와 unbound worker 사이의 계약이 남아 있습니다.

    **근거:** [설계:269](docs/design/agent-flow-v2-design.md:269)는 Codex에 기존 `run-command` bridge를 필수로 둡니다. 반면 [설계:222](docs/design/agent-flow-v2-design.md:222)는 task worker를 의도적으로 unbound·무claim으로 둡니다. [원장:315](references/v1@b421c977/regression-ledger/ledger.md:315)의 bridge는 현재 checkout·active run에 결속된 실제 session ID를 요구하며, [guard:213](references/v1@b421c977/tests/test_command_runner.py:213)은 env 추정·미결속·stale·sibling을 거부합니다. [대응표:138](docs/regression-ledger/v2-mapping.md:138)도 이 공백을 기록하지만 G1–G15에는 별도 해결 방향이 없습니다.

    **제안:** v2 bridge의 attempt 기반 인증·실행 경계·spool 귀속을 명시하거나, 진단용 비인증 관측으로 바꾸는 계약 변경을 명시하십시오. 기존 session 인증을 묵시적으로 제거해서는 안 됩니다.

13. **high / §18.2 G2·AGENTS.md INV-3 / 충돌 해결안이 상위 불변식을 약화합니다.**

    **주장:** leader 바이트 동일을 “v2 프로세스가 쓰지 않음”으로 바꾸면 외부 변경을 허용하는 더 약한 계약이 됩니다.

    **근거:** [AGENTS.md:13](AGENTS.md:13)은 run 수명 동안 leader working tree·refs의 바이트 동일을 요구합니다. [G2:468](docs/design/agent-flow-v2-design.md:468)은 이를 프로세스 무쓰기와 변화 귀속 판정으로 재정의하자고 합니다. 동시에 [설계:164](docs/design/agent-flow-v2-design.md:164)와 [신규 guard 목록:458](docs/design/agent-flow-v2-design.md:458)은 여전히 바이트 동일을 요구합니다.

    **제안:** G2를 현재 규칙 안에서 해결 가능한 것으로 취급하지 마십시오. 외부 사용자 변경 허용과 INV-3 중 어떤 계약을 바꾸는지 명시적으로 결정하고, AGENTS·설계·guard를 함께 정렬해야 합니다.

| 번호 | severity | 위치 | 핵심 문제 |
|---|---|---|---|
| 1 | high | #5 | DDD 승인 방어를 v1 전용으로 처분 |
| 2 | medium | #243 | v2 pre-merge 관측 계약까지 잔류 처리 `[추정]` |
| 3 | high | #224 | pin·승인 방어가 5단계로 지연 |
| 4 | high | #38·#178 | 진입점 일치·재작업 상한 guard 지연 |
| 5 | high | worktree 계약 6건 | 1단계 integration 생성 안전 guard 지연 |
| 6 | high | #197·#321·#406 | verify·review sandbox guard 지연 |
| 7 | high | #300·G15 | profile YAML 보호 범위·단계 누락 |
| 8 | medium | #142 | merge-base 계약을 불변 OID로 축약 |
| 9 | medium | #222 | 승인 밖 행동 변경의 사전 승인 요구 누락 |
| 10 | high | #255·G3 | CI 유예를 done 조건 제외로 확대 |
| 11 | high | #326·G3 | RED 인정·결속 조건 누락 |
| 12 | high | #326·G1 | bridge 인증과 unbound worker 충돌 미해결 |
| 13 | high | G2·INV-3 | 제안이 AGENTS 불변식과 충돌 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상:
- docs/regression-ledger/v2-mapping.md (v1 회귀 원장 275건 → v2 대응표; 기계판독본 v2-mapping.jsonl)
- docs/design/agent-flow-v2-design.md §18(특히 §18.2 설계 공백 G1–G15)와 이번 커밋 diff(`git show HEAD`)
근거 자료: references/v1@b421c977/regression-ledger/ledger.md (원장 정본, 각 행의 링크 #L 줄 번호), guards-index.md, AGENTS.md.

찾을 것(우선순위 순):
1. 처분 오류: `비해당`·`v1잔류`·`superseded`로 분류됐지만 실제로는 v2 표면(ledger, af start/status/continue/abort/verify-done, Stop gate, worktree, hook, installer, composition)에 걸려 `유지`여야 하는 항목. 회귀가 새는 방향이라 가장 중요하다.
2. 단계 오류: 1단계에서 이미 표면이 생기는데 3/5/6단계로 미뤄진 항목(1단계 guard 누락).
3. summary가 원장 계약을 왜곡하거나 핵심 조건을 빠뜨린 항목.
4. §18.2에 빠진 설계 충돌, 또는 G1–G15의 처분 방향이 원장 계약을 위반하는 경우(AGENTS.md "하지 않을 것" 포함).
5. 이번 diff의 reconcile/record 정정이 다른 절과 새로 모순되는 곳.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 원장 #N 또는 §위치 / 주장 / 근거(원장 줄·파일:줄 인용) / 제안`. 확인 못 한 추정은 `[추정]`. 마지막에 요약 표. 근거 없는 일반론은 쓰지 마라.
```
