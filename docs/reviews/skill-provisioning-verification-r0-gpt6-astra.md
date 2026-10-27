# R15 skill-provisioning-verification 제안 r0 적대적 리뷰 — GPT-6-astra (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/skill-provisioning-verification.md` r0. 처분은 r1 끝 처분표. (Fable 사용량 절약으로 이 제안은 리뷰 1건.)

**판정: r0 그대로 채택 불가.** 선언 기반 스택 선택과 `exec` 확장 방향은 타당하지만, 검증 누락·허위 증명 통과를 막는 계약과 실제 사용할 수 있는 경로가 부족합니다.

검토 기준은 HEAD `148449c`입니다. R14 작업 파일과 HEAD는 동일한 **r0**였으며 r1 처분표는 없었습니다. 기존 R14 리뷰의 staging·principal·export·일반적인 공급망 지적은 반복하지 않았습니다. 파일 수정·설치·실행은 하지 않았습니다.

1. **high / §0.1·K-F1·K-F8 / “스킬 이름 미확인”을 근거로 대안을 좁힌 사실 조사가 불완전합니다.**

   **주장:** 두 이름에 해당하는 공개 저장소가 실제로 있습니다. `r-irbe/proof-skills`는 Lean 4·Mathlib 스킬 모음이며, `michael-denyer/agent-formal-verify`는 Claude Code·Codex·Pi 대상으로 TLA+/TLC·Lean·Kani 워크플로를 제공합니다. Theorem의 공개 생성 파이프라인과 별개라는 구분이 필요합니다. “Theorem 생성기 비공개 → 등록·기여 스킬뿐 → 당장 적용 스택·수요 없음”은 사용자 요구 전체에 대한 결론으로 성립하지 않습니다.

   **근거:** [R15:48](docs/design/proposals/skill-provisioning-verification.md:48), [R15:183](docs/design/proposals/skill-provisioning-verification.md:183); 직접 읽은 [proof-skills README](https://github.com/r-irbe/proof-skills/blob/main/README.md), [agent-formal-verify README](https://github.com/michael-denyer/agent-formal-verify/blob/main/README.md). 각각 Apache-2.0, GPL-3.0-only로 표기합니다. 원래 사용자가 지칭한 저장소와 동일한지는 **[추정]**입니다.

   **대안:** 연구 성과, Theorem 서비스·checker, 독립적인 검증 스킬을 세 갈래로 비교하십시오. 현재의 이름 미확인은 “동명 프로젝트 확인, 사용자 지칭 대상·Theorem 연관성 미확인”으로 수정해야 합니다. kit 기본 금지는 유지하되 team tier 후보 비교에는 실제 스킬을 포함해야 합니다.

2. **critical / §3.2–3.4 / 대상 SHA의 wrapper가 receipt를 작성하면 에이전트가 자기 증명 결과를 만들 수 있습니다.**

   **주장:** 예제는 대상 checkout의 `tools/proof_check.py`를 실행합니다. 보호 대상에는 statement·semantics·fingerprint가 들어가지만 wrapper와 그 판정 의존성은 없습니다. worker가 wrapper를 수정해 Rocq를 실행하지 않고 `proved`, `assumptions: []`, `admitted: 0`을 출력해도, 수정된 SHA의 clean checkout과 전후 bracket은 정상입니다. 실행 파일의 **분류**와 JSON의 **형식**은 검사 수행의 진실성을 보장하지 않습니다.

   **근거:** [R15:191](docs/design/proposals/skill-provisioning-verification.md:191), [R15:199](docs/design/proposals/skill-provisioning-verification.md:199), [R15:211](docs/design/proposals/skill-provisioning-verification.md:211), [정본 원칙 1:50](docs/design/agent-flow-v2-design.md:50). Theorem은 검사 도구를 PR의 base 브랜치에서 실행하고, 검사기가 직접 theorem 타입 결속 wrapper를 생성합니다. [검사 계약](https://github.com/theorem-labs/oss-verify-proofs/blob/main/docs/checking.md)

   **대안:** wrapper·판정 parser·허용 가정 목록·build 지시를 검증 신뢰 집합으로 명시하고 worker 변경 시 승인 없이 사용하지 못하게 하십시오. 제어기가 기대 statement 집합과 receipt의 정확한 일치를 검사해야 합니다. 빈 배열·누락·중복·다른 fingerprint를 `proved`로 인정하지 않는 계약도 필요합니다. 현재 §7의 “검증자=피검증자” 잔여로 남기면서 “모델 신뢰가 개입하지 않는다”고 주장할 수는 없습니다.

3. **critical / K-F4·§3.4 / statement pin과 현재 코드 사이의 결속이 없습니다.**

   **주장:** 코드만 변경하고 기존 바이너리·statement·proof를 그대로 두면, checker는 옛 프로그램의 증명을 다시 통과시킬 수 있습니다. `evidence.exec.sha`는 검사한 checkout을 식별할 뿐, statement가 그 SHA의 코드에서 생성됐다는 증거가 아닙니다. 반대로 바이너리 수준 statement를 제대로 갱신하면 현재 규칙은 매 코드 변경을 `verification_target_changed` 승인 대상으로 만들 수 있습니다.

   **근거:** [R15:204](docs/design/proposals/skill-provisioning-verification.md:204), [R15:211](docs/design/proposals/skill-provisioning-verification.md:211). 연구는 컴파일된 바이너리에 대한 증명이며, 코드 패치 후 spec을 재생성했다고 명시합니다. [Anthropic 발표](https://www.anthropic.com/research/formal-verification). 공개 checker도 ELF hash 확인과 statement 생성 단계를 갖습니다. [검사 계약](https://github.com/theorem-labs/oss-verify-proofs/blob/main/docs/checking.md)

   **대안:** 사람이 승인하는 속성·semantics와 코드에서 기계적으로 파생되는 statement를 분리하십시오. `source SHA → build recipe/toolchain → binary digest → statement fingerprint → proof` 결속을 기록·검사해야 합니다. 이 사슬이 없으면 결과를 “현재 코드 검증”으로 표시하지 말고 특정 외부 바이너리 증명 검사로 한정해야 합니다.

4. **high / K-F3·§3.1·§3.3 / `assumptions != [] → fail`은 upstream checker의 계약과 다릅니다.**

   **주장:** “증명에서 임의 axiom을 선언하지 못한다”와 “검사 결과에 가정이 하나도 없어야 한다”를 혼동했습니다. Theorem은 Rocq primitive 및 표준 라이브러리 가정을 allowlist로 허용합니다. 현재 규칙은 upstream이 정상으로 인정하는 증명을 거부할 수 있습니다.

   **근거:** [R15:180](docs/design/proposals/skill-provisioning-verification.md:180), [R15:199](docs/design/proposals/skill-provisioning-verification.md:199); [실제 allowlist](https://github.com/theorem-labs/oss-verify-proofs/blob/main/toolchain/allowed-axioms.txt), [가정 감사 구현](https://github.com/theorem-labs/oss-verify-proofs/blob/main/tools/oft/check.py).

   **대안:** 승인·pin된 allowlist와 실제 가정을 대조하고 차집합이 있으면 실패시키십시오. 파싱 실패·unsafe kernel 설정·논리 변경도 실패여야 합니다. `rocqchk: never` 기본 자체는 upstream과 일치하지만, 기본 경로가 신선한 소스 컴파일과 가정 감사를 수행한다는 조건이 먼저입니다.

5. **high / K-P4·§2.4 / 영향 계산은 의존 방향과 미분류 경로 때문에 필수 검증을 빠뜨릴 수 있습니다.**

   **주장:** 예제의 `web depends_on shared`에서 `shared` 변경은 **역방향 의존 폐쇄**로 web을 포함해야 합니다. `closure_depends_on`은 방향을 정의하지 않았습니다. 또한 예제처럼 `repo(root: ., gates_always: true)`를 두면 영향 집합이 항상 비어 있지 않습니다. 루트 lockfile 변경이나 새 `apps/mobile` 추가가 repo만 선택하면 `∅ → all`은 작동하지 않습니다. repo의 generic gate가 0이어도 기존 애플리케이션 gate는 빠집니다.

   **근거:** [R15:21](docs/design/proposals/skill-provisioning-verification.md:21), [선언 예제:125](docs/design/proposals/skill-provisioning-verification.md:125), [한계·스택 추가:138](docs/design/proposals/skill-provisioning-verification.md:138). 정본은 profile gate 전체 실행을 요구합니다. [정본:374](docs/design/agent-flow-v2-design.md:374)

   **대안:** `s.depends_on ∩ affected ≠ ∅`인 소비자를 반복 추가한다고 정의하십시오. 미분류 변경·공통 설정·새 스택 신호는 빈 집합과 별도로 처리해야 합니다. 초기 기본값은 `all`, 팀이 영향 관계를 선언하고 검증한 경우에만 `affected`를 권합니다. #130·#138의 “유지”도 새 적용 집합의 완전성 조건을 붙여야 합니다.

6. **medium / §2.3–2.4·§4.1 / 순수 함수의 방향은 맞지만 재생 가능한 입력 계약이 덜 닫혔습니다.**

   **주장:** `next()`가 이미 기록된 경로를 읽는다는 설계는 INV-1·2에 맞습니다. 문제는 명시된 stack pin 필드에 `depends_on`, `gates_always`가 없고, changed-path 생성 규칙에 rename 양쪽 경로·삭제·경로 인코딩·diff 설정 독립성이 없습니다. 같은 ledger 재생과 같은 변경의 동일 관측은 별개의 계약입니다.

   **근거:** [pin 필드:133](docs/design/proposals/skill-provisioning-verification.md:133), [changed_paths:138](docs/design/proposals/skill-provisioning-verification.md:138), [레코드:243](docs/design/proposals/skill-provisioning-verification.md:243). v1은 rename 이전·이후 경로와 삭제 경로 보존을 이미 검사합니다. [원문 guard:778](references/v1@b421c977/tests/test_profile_routing.py:778)

   **대안:** 영향 규칙의 모든 입력을 bundle에 명시적으로 저장하십시오. 경로는 고정된 Git 관측 옵션·바이트 표현·정렬 규칙으로 만들고 base/target OID 및 receipt 채택 관계에 결속해야 합니다. 절단 시 `all` 규칙은 좋으며, rename·삭제·설정 차이 fixture를 추가해야 합니다.

7. **high / D-P1·D-P4·D-P6 / 팀 선언보다 env가 우선하고 팀의 gate 정책을 우회하는 출구도 열려 있습니다.**

   **주장:** 동료 한 명의 `AGENT_FLOW_PROFILE=generic`은 팀의 다중 stack 선언 전체를 `{default, generic, .}` 하나로 대체합니다. 같은 팀 파일이 같은 gate 집합을 보장하지 못합니다. 또한 팀 envelope가 `require_gates: refuse`일 때 `--allow-no-gates`를 안내하지만, 그 옵션이 팀 제한보다 강한지 정의하지 않았습니다.

   **근거:** [선택 순서:132](docs/design/proposals/skill-provisioning-verification.md:132), [개인 override:154](docs/design/proposals/skill-provisioning-verification.md:154), [gate 0 안내:162](docs/design/proposals/skill-provisioning-verification.md:162). 정본은 팀 envelope를 넘는 override에서 pin이 이깁니다. [정본:575](docs/design/agent-flow-v2-design.md:575)

   **대안:** 팀 선언이 있으면 env는 진단만 하거나 팀이 허용한 명시 override로 제한하십시오. 개인 override의 파일·병합 단위·삭제 의미도 선택 순서에 포함해야 합니다. #236의 단일 resolver·start pin 보존은 타당하지만, env 최우선까지 유지해야 한다는 근거는 부족합니다. 팀 `refuse`를 일반 CLI 옵션으로 낮추지는 못하게 하십시오.

8. **high / K-P3·§2.4 / 실행 root와 의존성 root를 동일시해 모노레포 지원을 스스로 제한합니다.**

   **주장:** 중앙 lockfile을 공유하는 `apps/web`, `packages/shared` 구조에서 하위 stack의 provisioning은 상위 lockfile을 사용할 수 없습니다. 권고대로 root를 `.`로 바꾸면 gate cwd와 경로 라우팅도 루트 기준으로 바뀝니다. 같은 profile의 여러 package는 `(profile, root)` 중복 금지에 걸릴 수도 있습니다. 이는 팀이 보통 하나로 관리하는 의존성을 스택마다 복제하거나 custom profile로 우회하게 만듭니다.

   **근거:** [중복·root 규칙:130](docs/design/proposals/skill-provisioning-verification.md:130), [상위 lock 금지:137](docs/design/proposals/skill-provisioning-verification.md:137). 기존 #286 변경의 핵심은 **대상 SHA의 환경**이지 lockfile이 실행 cwd에 반드시 있어야 한다는 조건이 아닙니다. [v2 대응표:190](docs/regression-ledger/v2-mapping.md:190)

   **대안:** `root`와 명시적인 `provision_root` 또는 lockfile 경로를 분리하십시오. 모두 동일한 대상 checkout 안에서 해결하고 자동 상위 탐색은 하지 않으면 기존 격리 계약을 유지할 수 있습니다. 공유 provisioning 캐시와 package별 gate 실행을 별도로 정의해야 합니다.

9. **high / K-P9·§2.6·§5 / 1a가 제공하는 선언과 안내를 실제 실행 기능이 따라오지 못합니다.**

   **주장:** 1a는 여러 exact 후보를 자동 선택하고 `stacks[]`를 받지만 다중 stack verify는 1b입니다. 1a에서 두 후보가 나오면 거부하는지, 하나만 실행하는지, 전부 실행하는지 결정이 없습니다. 배너는 `af stack confirm --from-detect`를 권하지만 그 명령은 1b입니다. 대화 미리보기도 1b의 `set --dry-run`에 의존합니다. v1보다 쉬워졌다는 핵심 경로가 1a 수용 조건에 없습니다.

   **근거:** [자동 선택:132](docs/design/proposals/skill-provisioning-verification.md:132), [대화 경로:158](docs/design/proposals/skill-provisioning-verification.md:158), [롤아웃:274](docs/design/proposals/skill-provisioning-verification.md:274), [종료 조건:284](docs/design/proposals/skill-provisioning-verification.md:284).

   **대안:** 1a를 단일 stack으로 명시 제한하고 그 버전에서 실행 가능한 확정 경로를 제공하거나, 다중 stack 실행까지 함께 올리십시오. 처음 설치·모호 탐지·동료 clone·스택 추가 네 흐름에서 실제 명령과 gate 실행 결과를 수용 기준으로 삼아야 합니다. 모호 rc 2는 합리적이지만 미구현 명령 안내는 아닙니다.

10. **medium / D-P7·§2.5·§10 / task 문구 제거에 명시적 `--concern`의 승격 계약까지 섞여 있습니다.**

    **주장:** 자연어 task만으로 required를 올리지 않는 것은 v1 계약과 맞습니다. 그러나 R15는 `--concern`도 offered로 한정하고 최종 입력 목록에서 제외합니다. v1은 명시 concern이 concern-only 그룹을 활성화하고 외부 스킬을 required로 승격하는 출구를 갖습니다. 이 부분까지 “유지”로 처리할 수 없습니다.

    **근거:** [R15:145](docs/design/proposals/skill-provisioning-verification.md:145), [처분표:367](docs/design/proposals/skill-provisioning-verification.md:367), [concern-only 원문 guard:761](references/v1@b421c977/tests/test_profile_routing.py:761), [명시 concern 승격 guard:617](references/v1@b421c977/tests/test_skill_matching.py:617).

    **대안:** task prose와 구조화된 명시 concern을 분리하십시오. concern을 pin된 라우팅 입력으로 유지하거나, 없애려면 #182 관련 처분을 변경으로 적고 동등한 명시 attach 경로를 제시해야 합니다. 스킬 선택과 완료 gate 자격도 구분해야 합니다.

11. **high / K-F3·D-F3·§3.3 / Docker 금지 이후의 대안은 아직 동작 가능한 checker 계약이 아닙니다.**

    **주장:** 현재 daemon 경유를 승인하지 않는 판단과 “Docker라는 낱말은 본질적으로 미분류”라는 판단은 다릅니다. `oft check`는 checker 이미지 **안에서** 수행되는 검사 명령입니다. 이를 Docker 의존 명령으로 통째로 제외하고 `rocq` 직접 실행으로 대체하면 binary 확인·statement 생성·wrapper 타입 검사·가정 감사가 빠집니다. 예제의 uv lock만으로는 Rocq·LPS·opam 의존성과 필요한 stack limit도 해결되지 않습니다.

    **근거:** [R15:179](docs/design/proposals/skill-provisioning-verification.md:179), [실행 분류:205](docs/design/proposals/skill-provisioning-verification.md:205), [미검증 목록:386](docs/design/proposals/skill-provisioning-verification.md:386). upstream은 checker 구성과 최소 1GiB stack hard limit을 명시합니다. [검사 환경](https://github.com/theorem-labs/oss-verify-proofs/blob/main/docs/checking.md)

    **대안:** 현 단계에서 지원되지 않는 daemon 경로를 거부하되, 실행 명칭 blacklist를 새 분류 체계처럼 쓰지 마십시오. 네 등급 안에서 **완전한 native checker 절차**의 provisioning·읽기 경로·scratch 출력·오프라인 동작을 먼저 검증해야 합니다. 그 전에는 “통합 가능 확장점”으로 표시하고 사용 가능한 기능으로 약속하지 않아야 합니다.

12. **high / §3.2–3.3·D-F2 / 필수 proof exec, profile gate, `not_applicable`의 관계가 닫히지 않았습니다.**

    **주장:** gate 자격은 profile `gates[]`의 같은 argv를 요구하지만 예제는 `verification.targets[].required`만으로 exec를 필수화합니다. 같은 argv를 gates에 추가하면 뒤의 `verify`가 다시 실행합니다. 추가하지 않으면 원칙 1상 gate가 아닌 필수 exec가 완료를 제약합니다. `not_applicable`로 exec를 통과시켜도 뒤의 profile gate가 무조건 실행되는지 불명확합니다. 또한 timeout을 `error` key라고 했지만 정본 exec에는 `fail`이 있고 예제 subgraph에는 timeout 경로가 없습니다.

    **근거:** [R15:193](docs/design/proposals/skill-provisioning-verification.md:193), [subgraph·필수 선언:200](docs/design/proposals/skill-provisioning-verification.md:200), [실패 분류:206](docs/design/proposals/skill-provisioning-verification.md:206); [정본 exec:370](docs/design/agent-flow-v2-design.md:370), [gate 자격:426](docs/design/agent-flow-v2-design.md:426).

    **대안:** 필수성·적용 대상·판정의 정본을 하나로 정하십시오. exec receipt를 최종 SHA의 run verify가 채택하는지, 별도 재실행하는지 명시해야 합니다. `not_applicable`은 제어기가 확정한 대상 집합이 비었을 때만 허용하고, receipt 누락과 구별하십시오. timeout·unavailable·검사 실패를 모두 포함한 완전한 전이표도 필요합니다.

13. **medium / K-F6·§3.5·§7 / 자원 요구 선언을 자원 상한 보장으로 서술합니다.**

    **주장:** `resources: {mem_gb: 20, cpus: 16}`과 시작 시 여유 자원 검사는 실행 중 메모리·CPU 제한이 아닙니다. 여러 task가 동시에 시작하면 각 검사가 통과해도 합계는 호스트 용량을 넘을 수 있습니다. `max_parallel`만으로는 이를 해결하지 못합니다. 별도 run chain은 run당 예산을 새로 시작하므로 전체 증명 작업의 비용 상한도 아닙니다.

    **근거:** [자원 선언:196](docs/design/proposals/skill-provisioning-verification.md:196), [비용 상한:215](docs/design/proposals/skill-provisioning-verification.md:215), [고갈 통제:324](docs/design/proposals/skill-provisioning-verification.md:324). 정본 비용 기록은 host 세션에 결측을 허용하고 예산은 run 단위입니다. [정본:554](docs/design/agent-flow-v2-design.md:554), [정본:585](docs/design/agent-flow-v2-design.md:585)

    **대안:** 요구량·예약량·강제 상한을 구분하고 지원 backend 및 초과 처분을 명시하십시오. chain 전체 상한이 없으면 없다고 표시해야 합니다. host 세션 작성 비용도 강제 제한으로 광고하지 말고, 관측 가능한 제어기 spawn 경로와 구분하십시오.

`123개 라이브러리·239개 진입점` 정정, checker와 LLM 작성자의 분리, kit 기본 미포함, host와 무관한 선언 방향은 유지할 수 있습니다. 메모리 엔진을 코어에 추가하는 직접 충돌은 발견하지 않았습니다. 다만 새로 확인한 `proof-skills`에는 지식 저장·MCP 구성도 포함되므로, 전체 패키지 반입과 필요한 proof 스킬 선별은 별도 결정이어야 합니다. [패키지 구성](https://github.com/r-irbe/proof-skills/blob/main/README.md)

| 결정 | 판정 | 채택 조건 또는 사유 |
|---|---|---|
| D-P1 선택 순서 | **수정 후 채택** | 팀 선언을 env가 통째로 대체하지 않게 변경. #236 추가 처분 명시 |
| D-P2 모호 탐지 rc 2 | **수정 후 채택** | 해당 배포 버전에서 실행 가능한 해결 명령 제공 |
| D-P3 스택별 override | **수정 후 채택** | profile 공통·stack별 override의 병합 순서와 최종 digest 정의 |
| D-P4 개인 override | **수정 후 채택** | 저장 위치·선택 순서·삭제 의미·팀 제한과의 관계 명시 |
| D-P5 빈 영향 집합 → all | **채택** | 단, 미분류 변경과 역방향 의존 처리를 대신하지 못함 |
| D-P6 gate 0 기본 warn | **수정 후 채택** | 팀 `refuse` 우회 금지, 지원하지 않는 스택과 의도적 무검증 구분 |
| D-P7 task 텍스트 제외 | **수정 후 채택** | 명시 concern 계약까지 폐기하지 말 것 |
| D-P8 깊이 3·제외 | **수정 후 채택** | 탐지 생략 범위 표시, 깊이 경계·로컬 ignore 차이 검증 |
| D-P9 status 재탐지 없음 | **채택** | pin 조회와 명시 detect/doctor 분리 타당 |
| D-P10 K-P9의 1a 범위 | **기각** | 다중 선언·단일 실행 및 미구현 확정 명령의 불일치 해소 필요 |
| D-F1 exec + subgraph | **수정 후 채택** | checker 신뢰 경계·현재 코드 결속·완전한 전이 계약 선행 |
| D-F2 영향 기반 not_applicable | **수정 후 채택** | profile gate와 같은 적용 집합 사용, 누락 receipt와 구별 |
| D-F3 Docker 일괄 금지 | **수정 후 채택** | 현 미지원 실행 경계 거부로 한정하고 native 대체 경로 검증 |
| D-F4 rocqchk 기본 never | **수정 후 채택** | 기본 검사에서 신선한 컴파일·타입 결속·가정 감사 보장 |
| D-F5 team tier·kit 기본 제외 | **수정 후 채택** | 실제 검증 스킬 후보 포함, 서비스 등록 스킬의 용도 분리 |
| D-F6 수치 정정·이름 미확인 유지 | **수정 후 채택** | 수치 정정 유지, 두 동명 저장소 존재와 연관성 미확인 구분 |
| D-F7 1단계 선택 checker gate | **수정 후 채택** | 일반 검사 관측으로만 허용; 보호·결속 없는 결과를 형식 검증 보증으로 표시하지 않음 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).

대상: docs/design/proposals/skill-provisioning-verification.md (r0 — 새 요구 R15: (A) 프로젝트 형태(스택)를 보고 스킬을 설치·선택하는 v1 방식의 대안 — "탐지는 제안, 선택은 선언", 모노레포 stacks[], 영향 스택 계산; (B) Anthropic·Theorem 형식 검증 연구를 agentFlow에 통합 — exec `proof-check` + subgraph, gate 자격, 스킬 배포).
사용자 요구 원문 취지: "agentFlow는 설치 시 프로젝트 형태를 보고 스킬이 설치되는데 더 좋은 방법이 있을지", "형식 검증(Anthropic+Theorem, theorem-labs/oss-verify-proofs, Claude는 proof-skills·Codex는 agent-formal-verify 스킬) 포함해 더 좋은 방법" — 프로덕트 수준, 회사 동료들과 사용, 여러 host.
근거: docs/design/agent-flow-v2-design.md(정본 최신), docs/design/proposals/*.md(skill-sources R14는 r1 개정 중일 수 있음 — 최신본·HEAD 둘 다), docs/reviews/*.md(이미 처분된 지적 반복 금지), docs/regression-ledger/v2-mapping.md, AGENTS.md, references/v1@b421c977/(profiles·skills·원장; 읽기 전용, 실행·import 금지). 외부 사실 주장(발표문·저장소·라이선스·수치·스킬 존재 여부)은 가능하면 직접 확인, 불가 시 [추정].

공격할 것:
1. 사용자 체감: "탐지는 제안, 선택은 선언"이 v1보다 실제로 쉬운가(처음 설치하는 동료, 모노레포, 스택 추가), 모호 탐지 rc 2·필수 gate 0 배너의 마찰, 팀 일관성.
2. INV-1·INV-2(영향 스택 = changed_paths 입력의 결정성), #236 변경의 정당성, R14 routed·출처 계층과의 정합, 1a 범위(K-P9)의 현실성.
3. 형식 검증: 사실 확인 결과의 정확성, gate 자격 조건(4등급·제어기 재실행·receipt)이 원칙 1을 지키는가, statement·semantics 변조(보상 해킹) 방어, 비용·시간 상한, Docker 금지의 결과(실제로 쓸 길이 남는가), kit 기본 금지·team tier 공급망.
4. AGENTS.md "하지 않을 것"(자기 신고 증거, 실행 파일 4등급, 메모리 엔진) 충돌, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄·URL) / 대안`. 추정은 [추정]. 마지막에 결정 항목(D-P1–D-P10, D-F1–D-F7)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
