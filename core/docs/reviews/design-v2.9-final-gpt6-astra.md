# 정본 v2.9 최종 점검(개발 착수 직전) — GPT-6-astra (Codex CLI 0.164.0, reasoning medium)

대상: 정본 v2.9 반영분, product-gaps r1, R15 r1. 처분은 v2.10 반영 기록.

검토 기준은 HEAD `d2c405d`입니다. 파일 수정·테스트 실행은 하지 않았으며 작업 트리는 깨끗합니다.

R15의 신뢰 집합·현재 코드와 증명의 결속·역방향 의존 폐쇄는 r1에서 설계 계약으로 보강됐습니다. 다만 아래 문제 때문에 “리뷰 전수 종결·개발 착수 가능” 판정은 어렵습니다.

1. **high / §5·§13, G-P7 / 비밀 차단보다 먼저 SPEC 원문이 ledger에 들어간다.**

   **주장:** 비밀이 든 `spec.md`를 작성하고 `continue`만 호출하면 `spec.observed.items[]`에 기록될 수 있습니다. 이후 `spec confirm`을 거부해도 append-only ledger의 원문은 남습니다. 초기 `spec.baselined`와 plan 자유 문자열도 검사 대상으로 명시되지 않았습니다. G F10의 처분은 완료되지 않았습니다.

   **근거:** 자동 관측·원문 포함 레코드 [정본:199](docs/design/agent-flow-v2-design.md:199), 검사 위치를 `spec confirm`·handoff collect로 한정한 [정본:556](docs/design/agent-flow-v2-design.md:556), “원문도 마스킹본도 ledger에 들어가지 않는다”는 [product-gaps:21](docs/design/proposals/product-gaps.md:21).

   **대안:** 모든 자유 문자열 유입 경로에 **append 전 공통 검사**를 적용하십시오. 비밀이 포함된 SPEC 관측은 원문 없는 오류 fact로 기록하고, 파일 수정 후 같은 run이 재개되는 guard를 추가해야 합니다.

2. **high / §6·§14.1, G-P1 / provider 재시도 소진의 복구 경로가 pin 규칙과 충돌한다.**

   **주장:** 새 계약은 `policy.override{provider_retry.max|model}` 뒤 재개하라고 하지만, 기존 계약은 override를 기록해도 pin이 이긴다고 합니다. 어떤 CLI 입력으로 유효 policy를 바꾸는지도 없습니다. 따라서 `exhausted=true`의 resume-closed를 구현할 단일 해석이 없습니다.

   **근거:** pin 우선 [정본:247](docs/design/agent-flow-v2-design.md:247), override를 통한 복구 [정본:254](docs/design/agent-flow-v2-design.md:254), 사용자 재시도 경로를 이 fact로 대체했다는 기각 사유 [product-gaps:81](docs/design/proposals/product-gaps.md:81).

   **대안:** 변경 가능한 키·사용자 입력·권한·envelope 제한·유효 policy 투영을 명시하십시오. 원래 pin을 보존하면서 승인된 override fact가 이기는 예외를 정의하고, 소진→상향→재개를 INV-9 guard로 고정해야 합니다.

3. **high / §6·§10.1, G-P5 / `attempt_cap`이 동시에 abort-only와 재평가형이다.**

   **주장:** 제안서는 schema 오류 상한을 `attempt_cap{cause:schema_errors}`로 기록하면서 재평가형이라고 합니다. 정본의 분류표는 `attempt_cap` 전체를 abort-only로 두며, plan 노드 표도 `schema_invalid` 제외를 반영하지 않았습니다.

   **근거:** 재평가형 정의 [product-gaps:19](docs/design/proposals/product-gaps.md:19), 상한 계열 [정본:253](docs/design/agent-flow-v2-design.md:253), plan 거부 집계 [정본:385](docs/design/agent-flow-v2-design.md:385), 새 비산입 규칙 [정본:597](docs/design/agent-flow-v2-design.md:597).

   **대안:** 분류를 `(reason, cause)` 기준으로 명시하고 plan 표·복구 표·고정 열거 guard를 함께 수정하십시오. schema 오류 11회와 의미적 거부 5회의 서로 다른 종단을 테스트해야 합니다.

4. **high / §9·§13, G-P8 / verify 읽기 제한으로 “비밀 없음”을 보장할 수 없다.**

   **주장:** `/etc`·`/opt` 전체를 허용하면서 verify가 비밀을 받지 않는다고 보장합니다. 예컨대 실행 UID가 읽을 수 있는 `/opt/company/credentials`는 허용 집합 안입니다. 또한 1a는 네트워크 제한이 없고, 1b에서도 미지원이면 `inherit`입니다. HOME·env 격리만으로 G F09가 닫히지 않습니다.

   **근거:** 허용 경로·네트워크 단계·보장 문구 [정본:360](docs/design/agent-flow-v2-design.md:360), 구조적 보장 재선언 [정본:556](docs/design/agent-flow-v2-design.md:556), 원래 지적 [holistic GPT 리뷰:99](docs/reviews/holistic-gap-gpt6-astra.md:99).

   **대안:** 시스템·toolchain 읽기 경로를 실제 필요한 범위로 줄이고 credential canary guard를 추가하십시오. 1a의 네트워크·읽기 잔여 범위는 보장에서 제외해야 하며, `network:none`의 실제 강제 여부도 구분해야 합니다.

5. **high / §15, G-P13 / 실행 kit 혼합 허용과 활성 run의 런타임 고정이 양립하지 않는다.**

   **주장:** 제안서는 다른 kit의 `continue`와 그 kit의 render·pricing을 허용합니다. 정본은 런타임이 bundle 밖에 있으므로 활성 run 중 설치 차단이 INV-2의 전제라고 합니다. 새 renderer가 같은 입력을 8,000토큰 초과로 만들면 표시만 바뀌는 것이 아니라 `render_overflow` 판정도 달라질 수 있습니다.

   **근거:** 혼합 허용 [product-gaps:27](docs/design/proposals/product-gaps.md:27), bundle 고정 [정본:603](docs/design/agent-flow-v2-design.md:603), 런타임 고정의 이유 [정본:607](docs/design/agent-flow-v2-design.md:607), render 상한 [정본:597](docs/design/agent-flow-v2-design.md:597).

   **대안:** 1a는 run의 renderer·pricing·해석 의미를 고정하고 다른 바이너리도 해당 버전 의미로 실행하게 하거나, 호환되지 않으면 명시적으로 거부하십시오. 단순 `inconclusive` 표시는 결정성 충돌을 해결하지 못합니다.

6. **high / §20.2 / 1a 166행의 PR 배정이 완결되지 않았다.**

   **주장:** JSONL의 `sub=1a`는 **166행**입니다. PR 표의 정확한 area 이름 또는 명시된 원장 번호로 연결되는 것은 **159행**, 빠지는 것은 **7행**입니다. 116행은 여러 PR에 중복 연결돼 “먼저 쓸 guard”의 최초 담당도 불명확합니다. 정본 종료 조건의 165행은 이전 집계입니다.

   **근거:** 배정 규칙 [정본:772](docs/design/agent-flow-v2-design.md:772), 잘못된 집계 [정본:792](docs/design/agent-flow-v2-design.md:792). 누락과 권장 배정은 다음과 같습니다.

   | 누락 원장 | 대응표 근거 | 권장 최초 담당 |
   |---|---|---|
   | #85 | [대응표:370](docs/regression-ledger/v2-mapping.md:370) | PR 1 scaffold |
   | #230·#317·#339 | [대응표:420](docs/regression-ledger/v2-mapping.md:420) | PR 1 배포 산출물 검사, PR 4 설치 검사 |
   | #359 | [대응표:441](docs/regression-ledger/v2-mapping.md:441) | PR 1 배포 산출물 검사 |
   | #32 | [대응표:402](docs/regression-ledger/v2-mapping.md:402) | PR 9 reviewer |
   | #342 | [대응표:338](docs/regression-ledger/v2-mapping.md:338) | PR 4 install |

   **대안:** 166행 각각에 최초 guard PR을 하나 배정하고 후속 확장은 별도 표기하십시오. area 단위 포괄 문구 대신 전수 대응 검사를 두는 편이 명확합니다.

7. **high / §20.2 / 현재 PR 순서는 각 PR의 RED→GREEN 조건을 충족하지 못한다.**

   **주장:** PR 7은 모호 탐지·auto pin guard를 요구하지만 탐지기는 PR 15에서 구현합니다. PR 8은 verify 경계를 구현하지만 Landlock profile은 PR 9입니다. PR 9의 `done` 도달은 PR 10의 그래프 해석기에 의존합니다. PR 15는 PR 14에 의존하면서 동시에 PR 14와 병렬 가능하다고 적혀 있습니다.

   **근거:** [PR 7:782](docs/design/agent-flow-v2-design.md:782), [PR 8:783](docs/design/agent-flow-v2-design.md:783), [PR 9:784](docs/design/agent-flow-v2-design.md:784), [PR 10:785](docs/design/agent-flow-v2-design.md:785), [PR 15:790](docs/design/agent-flow-v2-design.md:790).

   **대안:** 탐지 순수 함수·fixture는 PR 7 이전, verify sandbox는 PR 8 이전으로 이동하십시오. `done` 통합 검사는 PR 10 이후에 배정하고, PR 15의 staging 공통부 의존과 병렬 가능 범위를 분리해야 합니다.

8. **medium / R15 §2.3·§5, §20.2 / 두 clone의 전체 `stacks[]` 바이트 동일 조건은 관측 필드와 충돌한다.**

   **주장:** `stacks[]`에는 `signals`·`disagreement`·`ignored_overrides`가 포함됩니다. 동일한 팀 선언이라도 한 clone의 로컬 ignore가 신호를 숨기거나 비허용 override가 있으면 이 필드는 달라져야 합니다. 전체 바이트 동일과 로컬 불일치 기록을 함께 요구할 수 없습니다.

   **근거:** 탐지 입력 [R15:140](docs/design/proposals/skill-provisioning-verification.md:140), 관측을 포함한 pin [R15:142](docs/design/proposals/skill-provisioning-verification.md:142), 바이트 동일 종료 조건 [R15:298](docs/design/proposals/skill-provisioning-verification.md:298).

   **대안:** gate 선택에 쓰는 선언 투영과 진단 provenance를 분리하고, 동일성 검사는 선언·유효 gate 집합에 적용하십시오. 진단 차이가 Decision에 영향을 주지 않는 guard를 별도로 두면 됩니다.

9. **medium / product-gaps §3 / G F01의 기각 사유가 원래 제안을 잘못 해석한다.**

   **주장:** 원래 리뷰는 큰 모델이 필요하다는 **상태 반환**을 제안했습니다. 처분은 이를 자동 모델 선택으로 바꿔 읽고 silent fallback 금지와 충돌한다고 기각합니다. 사용자에게 분해·새 run 선택을 안내하는 것은 silent fallback이 아닙니다. per-node 스킬 바이트 예산도 전체 입력·출력·도구 결과 예약량의 대체가 아닙니다.

   **근거:** 원래 제안 [holistic GPT 리뷰:19](docs/reviews/holistic-gap-gpt6-astra.md:19), 기각 사유 [product-gaps:76](docs/design/proposals/product-gaps.md:76).

   **대안:** `render_overflow`가 1a의 render 산출물 예산만 다룬다는 범위를 명시하고, 전체 컨텍스트 예산은 후속 과제로 남기십시오. 기각 이유는 범위·측정 부족으로 고쳐야 합니다.

10. **high / §31 D-M11·INV-9 / stale `index.lock`의 잠정 기본값은 단순 선호가 아니라 불변식 충돌이다.**

    **주장:** §14.1은 `.git` 아래 stale lock을 사용자가 제거하는 환경 조치로 설명하지만, INV-9는 그 위치의 파일을 사람이 편집·삭제하는 단계가 0이라고 합니다. §31에 잠정값으로 모았다고 이 모순이 해소되지는 않습니다.

    **근거:** 금지와 예외가 함께 있는 [정본:186](docs/design/agent-flow-v2-design.md:186), 실제 복구 절차 [정본:575](docs/design/agent-flow-v2-design.md:575), 잠정값 [정본:975](docs/design/agent-flow-v2-design.md:975), [AGENTS.md:19](AGENTS.md:19).

    **대안:** 사람이 내부 파일을 삭제하지 않는 제품 복구 경로를 먼저 설계하십시오. 수동 제거를 유지하려면 INV-9·AGENTS.md의 약속을 바꾸는 별도 결정임을 명시해야 합니다.

§31에 관해서는 **기존 잠정값을 그대로 구현하기 위한 추가 사용자 결정이 반드시 필요한 항목은 없습니다.** §31은 잠정값을 이미 적용한다고 명시하고([정본:957](docs/design/agent-flow-v2-design.md:957)), 반영 승인도 기록돼 있습니다([product-gaps:3](docs/design/proposals/product-gaps.md:3)). 수치 조정·YAML crate·후속 단계 예산을 착수 승인으로 다시 묶을 근거는 없습니다. 다만 D-M11을 수동 삭제 방식으로 유지하려면 **INV-9 완화에 대한 사용자 결정**이 필요합니다. 위 모순의 기술적 수정은 사용자 선호 질문으로 대신할 수 없습니다.

**개발 착수 가능 여부: 아니오(차단 항목: 1–7, 10).**

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).
대상: 정본 docs/design/agent-flow-v2-design.md v2.9 반영분(`git show HEAD`)과 새 제안서 docs/design/proposals/product-gaps.md r1, R15 r1(docs/design/proposals/skill-provisioning-verification.md). 이 반영은 리뷰 1건(R15)과 holistic 리뷰 2건(docs/reviews/holistic-gap-*.md)의 처분이다.
찾을 것(개발 착수 직전 마지막 점검): (1) 처분이 리뷰 지적을 실제로 닫았는가, 기각 사유가 타당한가, (2) v2.9 반영이 정본의 다른 절·AGENTS.md·INV-1~9와 새로 모순되는 곳, (3) §20.2 1a 개발 계획 표의 실현 가능성·의존 순서 오류·PR별 guard 누락(대응표 1a 166행이 빠짐없이 어느 PR에 배정됐는가), (4) §31 잠정 기본값 중 1a 착수 전에 반드시 사용자 결정이 필요한 것.
출력(한국어): 항목마다 `severity / 위치 / 주장 / 근거(파일:줄) / 대안`. 마지막에 "개발 착수 가능 여부: 예/아니오(차단 항목)". 근거 없는 일반론 금지.
```
