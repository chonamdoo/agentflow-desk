# R14 skill-sources 제안 r0 적대적 리뷰 — GPT-6-astra (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/skill-sources.md` r0. 처분은 r1 끝 처분표.

**판정: r0 그대로는 채택 불가입니다.** 핵심 방향인 노드별 명시적 부착·제어기 주입은 타당하지만, treatment 식별, 전달 증명, staging 경계에 먼저 해결해야 할 결함이 있습니다.

기준 HEAD는 `f7e63aebf900cd2a22b988d1fb699ef79853be9b`입니다. 정본 v2.6과 `multi-host`·`multi-work`의 HEAD 및 수정 중인 r1을 대조했습니다. 파일 수정·테스트 실행·참조 코드 import는 하지 않았습니다. 아래 실행 결과 예상은 `[추정]`으로 표시했습니다.

1. **critical / §2.3·K-S6 / 서로 다른 노드 배치가 같은 treatment로 식별됩니다.**

   **주장:** 그래프 원문 digest는 유지하고 T에는 `skills{name: sha}`만 추가합니다. 따라서 같은 스킬을 `work`에서 다른 호환 노드로 옮기거나 `[a,b]`를 `[b,a]`로 바꾸면, 주입 위치·순서는 달라지지만 명시된 T 입력은 같습니다. `digest_expanded`는 측정 키에서 제외됩니다. “attach overlay는 treatment 변경”이라는 핵심 약속을 충족하지 못하며, 기존 측정 결과를 다른 배치에 적용할 수 있습니다.

   **근거:** [skill-sources.md:122](docs/design/proposals/skill-sources.md:122), [127–130의 계산 규칙](docs/design/proposals/skill-sources.md:127), [정본:441](docs/design/agent-flow-v2-design.md:441).

   **대안:** T에 canonical `node_path → ordered[{skill_digest, inject_digest, angle}]` 매핑과 dependency·routing 규칙 digest를 포함하십시오. 위치 변경·순서 변경·같은 집합의 다른 배치가 각각 다른 T가 되는 반례 테스트가 필요합니다.

2. **high / §2.4–2.5·D-S17 / `render.emitted`는 LLM 로드 증명이 아니며, 본문 1회 정책은 재진입을 깨뜨립니다.**

   **주장:** reviewer는 기동 **전**, host worker는 출력 시점에 기록합니다. 레코드 append 뒤 출력 실패·프로세스 사망이 발생하면 기록은 있지만 전달은 없습니다. 이후 같은 attempt의 `continue`가 참조 줄만 출력하면 누락이 지속됩니다. 압축 뒤 degraded host의 재획득도 에이전트가 `af render`를 호출해야 하므로 “무조건 전달”이 아닙니다. INV-2는 같은 Decision을 보장하지, 채널 수신이나 컨텍스트 보존을 보장하지 않습니다.

   **근거:** [skill-sources.md:147](docs/design/proposals/skill-sources.md:147), [153–154](docs/design/proposals/skill-sources.md:153), [정본의 INV-1·2:169](docs/design/agent-flow-v2-design.md:169), [append 후 효과 복구:514](docs/design/agent-flow-v2-design.md:514).

   **대안:** `prepared/emitted/transport-confirmed/unknown`을 구분하고 status도 “로드됨” 대신 확인한 수준을 표시하십시오. render는 언제나 재구성 가능해야 하며, 중복 억제는 전달 채널의 재시도 계약으로 해결해야 합니다. `done` 전제로 삼지 않는 결정은 유지하십시오.

3. **high / §2.3·D-S8·D-S18 / “빼기”가 의존성·라우팅에 의해 취소됩니다.**

   **주장:** detach를 적용한 **뒤** `requires_skills` 폐쇄를 추가합니다. A가 B를 요구하면 B를 detach해도 다시 붙습니다. 그래프 원래 `skills[]`까지 detach할 수 있는지도 불분명합니다. 5단계 routed 스킬 역시 뒤늦게 append됩니다. 선택기에서 끈 항목이 실제로는 다시 전달되는 상황을 현재 규칙이 설명하지 않습니다.

   **근거:** [overlay 순서:127](docs/design/proposals/skill-sources.md:127), [routed 추가:164](docs/design/proposals/skill-sources.md:164), [선택기:215](docs/design/proposals/skill-sources.md:215).

   **대안:** 명시 부착·그래프 기본·의존성·라우팅을 별도 원인으로 표시하고 최종 해석 집합을 미리보기에 보여주십시오. 필수 의존성 제거는 부모 제거를 함께 제안하거나 명시적으로 거부해야 합니다. diamond dependency의 중복 제거·순서·복수 원인 기록도 결정해야 합니다.

4. **high / §2.1·K-S5·D-S1 / 팀 pin이 같아도 동료의 실제 스킬 집합은 달라집니다.**

   **주장:** local/user가 team/project보다 우선하고 개인 detach도 기본 허용입니다. 따라서 같은 `team.yaml`을 pull한 두 동료가 다른 본문을 실행하는 것은 예외가 아니라 기본 동작입니다. `lock`도 잠근 스킬이 참조하는 다른 이름의 dependency까지 고정한다는 규칙이 없습니다. “팀 pin 파일로 같은 스킬 집합”이라는 R14 문안은 과장입니다.

   **근거:** [R14:57](docs/design/proposals/skill-sources.md:57), [우선순위·lock:97](docs/design/proposals/skill-sources.md:97), [개인 detach:121](docs/design/proposals/skill-sources.md:121), [dependency:174](docs/design/proposals/skill-sources.md:174).

   **대안:** 팀 attach는 source-qualified identity와 digest로 해석하고 개인 대체는 명시적 override로 만드십시오. “팀 기준 집합”과 “이 기계의 최종 집합”을 나란히 보여주고, lock이 이름·본문·의존성 폐쇄 중 무엇을 잠그는지 정의해야 합니다.

5. **high / K-S8·§4.1·D-S9 / 이중 로드 방지와 팀 정책 보존을 동시에 보장할 수 없습니다.**

   **주장:** Codex 팀 정책을 그대로 보존하면 `allow_implicit_invocation: true`도 보존됩니다. 이는 추상적인 가능성이 아니라 v1 guard의 명시적 fixture입니다. `host_delivery: implicit`도 허용합니다. 따라서 붙인 본문을 제어기가 주입하면서 host가 다시 로드하는 경로가 그대로 남습니다. 명시 호출도 현재 run의 bundle과 다른 export 본문을 추가할 수 있습니다.

   **근거:** [skill-sources.md:177](docs/design/proposals/skill-sources.md:177), [183](docs/design/proposals/skill-sources.md:183), [251–257](docs/design/proposals/skill-sources.md:251), [팀 implicit=true 보존 guard:204](references/v1@b421c977/tests/test_custom_skill_install.py:204).

   **대안:** 정책을 보존해야 해서 explicit-only를 보장하지 못하면 AF 소유 export를 생략하고 충돌을 표시하십시오. 이미 존재하는 외부 host 사본은 관측만 가능하므로 “중복 방지 보장” 범위에서 제외해야 합니다. 명시 호출 시에도 현재 pin과 export digest 차이를 보여주십시오.

6. **high / §4.1·§7.2–7.3 / 실행 가능한 host 메타데이터가 프롬프트 사본으로 통과합니다.**

   **주장:** 제안서는 skill frontmatter에 `hooks`가 존재한다고 설명하면서, export는 키 하나를 보강하는 파생 사본으로 정의합니다. 그러면서 모든 export를 hook integrity 밖에 둡니다. `[추정]` 해당 메타데이터를 host가 실행하면, “스킬 스크립트는 hook 경로에 들어갈 수 없다”는 주장과 충돌합니다. 본문 `!command` 실행 가능성도 인정하면서 결정을 5단계로 미뤘습니다.

   **근거:** [host 메타데이터 설명:42](docs/design/proposals/skill-sources.md:42), [파생 사본·integrity 제외:256](docs/design/proposals/skill-sources.md:256), [297–300](docs/design/proposals/skill-sources.md:297), [정본 4등급:501](docs/design/agent-flow-v2-design.md:501).

   **대안:** 1a export부터 프롬프트 전용 metadata allowlist를 정하십시오. 실행 기능을 보존하려면 별도 실행 자산 계약·등급·검증이 필요합니다. 지원되지 않는 기능은 export를 거부하거나 생략하고 이유를 표시해야 합니다.

7. **high / §5·§8.3·D-S6·D-S15 / 활성 run 대화 경로가 문서 안에서 허용과 거부로 동시에 정의됩니다.**

   **주장:** §5는 bound int ws 에이전트의 `af skill attach`를 staging한다고 합니다. §8.3은 같은 쓰기 동사를 linked worktree에서 rc 2로 거부합니다. 또한 정본 §15는 설치 등급 호출을 활성 run에서 쓰기 0으로 거부하지만, 제안은 같은 분류로 runtime staging과 캐시 쓰기를 허용합니다. staging 자체가 INV-3 위반이라는 뜻은 아닙니다. **예외의 계약과 경계 분류가 빠졌다는 뜻입니다.**

   **근거:** [staging:271–273](docs/design/proposals/skill-sources.md:271), [linked worktree 거부:339](docs/design/proposals/skill-sources.md:339), [정본:538–540](docs/design/agent-flow-v2-design.md:538), [R13 r1:96](docs/design/proposals/multi-work.md:96).

   **대안:** “변경 요청 기록”과 “설치 적용”을 내부 연산으로 분리하십시오. bound 자기 ws에서 허용되는 요청 기록의 범위, 호출 principal, 실제 쓰기 경로를 명시하고 설치 적용은 모든 활성 run 종료 뒤에만 허용해야 합니다. lifecycle 면제 동사는 늘리지 마십시오.

8. **high / §3.1·§5 / 미리보기 승인 대상과 staging 적용 대상이 결속되지 않습니다.**

   **주장:** dry-run 뒤 같은 argv를 다시 실행할 뿐, 사용자가 본 before/after digest를 적용 전제로 요구하지 않습니다. 그 사이 pull·다른 세션·source 갱신이 발생하면 다른 계획을 실행할 수 있습니다. staging도 base digest·취소·충돌·소비 완료 지점이 없습니다. 선언 적용→validator 순서는 실패 시 선언·receipt·index를 어디까지 복구하는지 불명확하고, 기존 install의 commit 지점인 kit generation은 올리지 않습니다.

   **근거:** [SkillChange·트랜잭션:205–206](docs/design/proposals/skill-sources.md:205), [적용 순서·generation:271–272](docs/design/proposals/skill-sources.md:271), [정본 install commit:538](docs/design/agent-flow-v2-design.md:538).

   **대안:** 계획에 expected declaration/source digest와 operation ID를 넣고 lease 안에서 CAS 검증하십시오. 임시 트리에서 검증한 뒤 원자적으로 publish하고, crash 재실행·staging 소비를 멱등화해야 합니다. staged 취소·충돌 확인도 사용자 경로에 포함해야 합니다.

9. **high / §7.1·K-S13 / commit+digest는 자료화 안전성과 실행 경계를 대신하지 못합니다.**

   **주장:** git blob 추출 방향은 좋지만 symlink mode, submodule, tar 경로 탈출·hardlink, `inject[]`의 `../`, 압축 해제 크기 상한 처분이 없습니다. V27의 절대 경로 금지만으로는 부족합니다. 또한 credential helper 허용 근거는 “run 수명 밖 설치”인데 §5에서는 활성 run 중 source fetch를 허용합니다. 문서의 예외 근거가 스스로 성립하지 않습니다.

   **근거:** [자료화·credential helper:289–290](docs/design/proposals/skill-sources.md:289), [활성 run fetch:271](docs/design/proposals/skill-sources.md:271), [V27:330](docs/design/proposals/skill-sources.md:330), [동시 refresh 보존 guard:185](references/v1@b421c977/tests/test_skill_source_refresh.py:185).

   **대안:** 허용 파일 종류·경로 정규화·링크 처리·총량 제한·검증한 동일 바이트의 publish 계약을 정하십시오. 활성 run staging에서는 네트워크를 연기하거나, 별도 fetch 경계와 helper 실행 정책을 명시해야 합니다. 서명 검증을 앞당기는 것만으로 이 문제는 해결되지 않습니다.

10. **high / §2.4·§2.7·#233 처분 / 필수 reference 본문 전달이 선택적 읽기로 후퇴합니다.**

    **주장:** `inject` 기본은 `SKILL.md`뿐이고 동반 파일은 목록만 전달합니다. 기존 `requires_docs`를 inject에 포함한다는 규칙은 없습니다. 그러나 v1 guard는 작성자와 **각 reviewer**에게 필수 reference 본문이 포함됨을 검사합니다. #233 처분표도 미선택 reference의 tracking·digest 검증 보존을 빠뜨렸습니다. “pending을 Clean으로 바꾸지 않는다”만 유지해서는 기존 계약을 보존하지 못합니다.

    **근거:** [새 주입 기본값:145](docs/design/proposals/skill-sources.md:145), [manifest 호환:180–182](docs/design/proposals/skill-sources.md:180), [#233 처분:433](docs/design/proposals/skill-sources.md:433), [실제 본문 assertion:218](references/v1@b421c977/tests/test_architecture_skill_contract.py:218), [미선택 reference guard:329](references/v1@b421c977/tests/test_architecture_skill_contract.py:329).

    **대안:** legacy `requires_docs`를 필수 주입 폐쇄로 변환하고 예산에 포함하십시오. 미선택 reference도 pin·tracking 검증에 남기십시오. 변경할 계약은 #223·#233까지 분해해 명시해야 합니다.

11. **high / K-S7·§2.5·V24 / 바이트 상한은 컨텍스트 수용 보장이 아니며 모든 실패를 start에서 잡을 수도 없습니다.**

    **주장:** 32/96/192 KiB는 스킬 바이트 상한입니다. prompt·fact·handoff·host 추가 컨텍스트를 포함한 모델 입력의 token 상한은 아닙니다. V24도 `per_render`를 “추정”한다고 합니다. 5단계 routed 집합은 plan rev·task에 따라 invocation 진입 때 결정되므로, 모든 전달 불가를 start에서 잡는다는 §2.5 주장과도 맞지 않습니다.

    **근거:** [예산:146](docs/design/proposals/skill-sources.md:146), [start에서 모두 검출한다는 주장:154](docs/design/proposals/skill-sources.md:154), [동적 routing:164](docs/design/proposals/skill-sources.md:164), [V24:327](docs/design/proposals/skill-sources.md:327).

    **대안:** 저장·주입 바이트 한도와 provider 요청 수용 검사를 분리하십시오. invocation별 최종 render 검사와 실패 상태가 필요합니다. 사용자에게 원인별 크기와 제거 가능한 부착을 보여주되 자동 절단·강등은 하지 않는 방향이 맞습니다.

12. **medium / §3.2–3.7·D-S4·D-S7 / “대화 한 턴”과 명령 암기 없는 UX가 아직 성립하지 않습니다.**

    **주장:** 구체적인 “work에서 X 빼줘”에도 항상 별도 채팅 확인을 요구하고, 다음 start에서 digest 확인을 다시 요구할 수 있습니다. 되돌리기는 git revert·파일 편집으로 남습니다. 발견성 카드는 현황만 보여주며 변경 경로 진입점은 명시하지 않습니다. 선택기 journal은 `human(tty)`인데 쓰기 principal 규칙에는 bound chat·harness·CI만 있습니다. run 이전 generic/TTY 사용자의 권한 경로도 빠졌습니다.

    **근거:** [한 턴 요구:57](docs/design/proposals/skill-sources.md:57), [추가 확인:130](docs/design/proposals/skill-sources.md:130), [대화·principal:209–210](docs/design/proposals/skill-sources.md:209), [발견성:223](docs/design/proposals/skill-sources.md:223), [TTY·undo:233–239](docs/design/proposals/skill-sources.md:233).

    **대안:** 사용자가 대상·범위를 명시한 가역 변경은 그 요청을 승인으로 인정하고, 미확정 노드·팀 공유 영향·새 source 신뢰가 있을 때만 질문하십시오. status에 “변경/되돌리기” 진입 안내를 넣고 `human(tty)`·unbound 대화 principal을 정의하십시오. 확인을 유지한다면 “한 턴” 약속을 수정해야 합니다.

13. **medium / §2.2·§3.4·§3.6 / 파일 편집 경로와 “네 경로 동일 바이트” guard가 서로 모순됩니다.**

    **주장:** 파일 편집은 공백 차이만으로 원문 digest가 달라진다고 설명하면서, guard는 네 경로가 같은 선언 바이트·pin을 만든다고 요구합니다. 이는 임의의 정상 손 편집에 성립하지 않습니다. index는 파생 캐시인데 list는 index만 투영하고 check는 쓰기 0입니다. 새 파일 배치·손 편집 뒤 index를 누가 언제 재생성하는지도 없어, “한눈에 보기”가 낡은 상태를 보여줄 수 있습니다.

    **근거:** [index:123](docs/design/proposals/skill-sources.md:123), [파일 편집 digest:219](docs/design/proposals/skill-sources.md:219), [수렴 guard:229–236](docs/design/proposals/skill-sources.md:229).

    **대안:** raw provenance digest와 canonical resolved digest를 분리하십시오. 경로 간 동등성은 최종 노드별 부착·순서·본문으로 검증해야 합니다. list/check의 읽기 전용 재계산 또는 명시적인 stale 표시를 정하고, 선언·다음 run·현재 pin·출력 사실을 구분해 보여주십시오.

14. **high / §2.2·§4·§8·R12/R13 접점 / 최신 r1과 합칠 스키마·소유권 결정이 남아 있습니다.**

    **주장:** R14 예시는 R12 HEAD의 `composition.digest`를 사용하지만 r1은 kit `{id,version}`/custom `{path,blob_digest}`로 구분합니다. R14의 `policy.skills`와 R12의 `policy_envelope` 관계도 없습니다. strict schema에서는 그대로 합칠 수 없습니다. R12 r1 `register`는 `skill_links[]`까지 소유하는데 R14는 별도 export/unexport를 추가합니다. 공유 staging/journal도 R13의 run 간 공유 입력·쓰기 allow-list에 추가해야 합니다.

    **근거:** [R14 스키마:103](docs/design/proposals/skill-sources.md:103), [export 소유권:245](docs/design/proposals/skill-sources.md:245), [R12 r1 register:124](docs/design/proposals/multi-host.md:124), [R12 r1 team schema:197](docs/design/proposals/multi-host.md:197), [R13 공유 입력:100](docs/design/proposals/multi-work.md:100).

    **대안:** 통합 schema 하나와 공동 fixture를 먼저 확정하십시오. 정책 상한 병합, `team_pin_changed`/`skill_changed` 중복 처리, register/export의 receipt 소유자, staging 공유 범위를 결정해야 합니다. 이는 단순 validator 번호 재배정 문제가 아닙니다.

15. **high / K-S15·§9·D-S16 / 1a가 “최소 범위”이면서 핵심 경로 검증은 뒤로 밀립니다.**

    **주장:** 1a에 다섯 계층 중 네 계층, overlay, 여러 쓰기 동사, journal·staging, export, 신규 레코드·validator를 넣습니다. 반면 선택기는 1b, 실제 대화 행동 검증은 5단계이며 1a는 entry 문안 존재 검사뿐입니다. “네 경로 수렴” guard도 선택기가 없는 1a에 있습니다. 같은 노드에 붙인 local 스킬 하나가 fixture reviewer까지 도달하는 종료 조건으로는 팀 협업·재진입·대화 변경 UX를 검증하지 못합니다.

    **근거:** [K-S15:33](docs/design/proposals/skill-sources.md:33), [문안 존재 검사:212](docs/design/proposals/skill-sources.md:212), [guard 단계:342](docs/design/proposals/skill-sources.md:342), [롤아웃·종료 조건:350–366](docs/design/proposals/skill-sources.md:350).

    **대안:** 1a는 tracked project 스킬과 local override, 최종 집합 조회, 결정적 render·재시도, 하나의 명확한 변경 경로로 줄이십시오. staging·user 전역 계층·native export는 뒤로 미룰 수 있습니다. 대신 두 clone 동일 해석, 출력 유실 복구, 자연어 attach/detach 왕복을 초기 수용 기준으로 올리십시오.

16. **medium / K-S14·D-S14 / 항상 배너는 원칙 6의 필수조건이 아닙니다.**

    **주장:** 원칙 6은 측정 없는 default 승격을 금지합니다. 동일한 custom T를 매번 크게 경고해야 한다는 규칙은 아닙니다. 제안은 custom·미부착·shadowing·host 중복·degraded·변경 주체 배너를 함께 늘립니다. `[추정]` 상시 경고가 정상 사용 상태가 되면 실제 source 변경이나 새 shadowing이 묻힐 수 있습니다.

    **근거:** [정본 원칙 6:53](docs/design/agent-flow-v2-design.md:53), [항상 custom:279](docs/design/proposals/skill-sources.md:279), [경고 집합:325–333](docs/design/proposals/skill-sources.md:325), [D-S14:409](docs/design/proposals/skill-sources.md:409).

    **대안:** 미측정 상태는 지속적인 badge·pin으로 남기고, 눈에 띄는 배너는 처음 사용하는 T와 변경·충돌에 집중하십시오. 표시 빈도 조절과 measured/default 승격은 별개입니다. 팀 자기 선언을 측정으로 인정할 필요는 없습니다.

17. **low / §2.4 / 안정 prefix 설계가 없습니다.**

    **주장:** render 맨 앞에 run·node·spec/plan rev 같은 가변 header를 놓고 그 뒤에 큰 prompt·skill 본문을 둡니다. 같은 본문을 여러 invocation에서 재사용하더라도 앞부분이 달라집니다. `[추정]` prefix 기반 캐시를 사용하는 provider에서는 재사용 기회를 줄일 수 있습니다. 본문을 한 번만 출력하는 D-S17은 캐시 설계의 대체물이 아닙니다.

    **근거:** [render 순서:135–143](docs/design/proposals/skill-sources.md:135), [본문 1회:147](docs/design/proposals/skill-sources.md:147).

    **대안:** 안전 규칙을 포함한 안정 prefix와 가변 invocation suffix를 구분하고 직렬화 버전을 pin하십시오. 효과는 provider별 cached-input usage로 측정하되, 전달·재진입 보장을 먼저 유지해야 합니다.

회귀 처분은 다음처럼 정리해야 합니다.

- **#109 변경은 정당합니다.** 배치 활성 폐지는 명시적 노드 부착 요구에 부합합니다. 다만 기존 동작은 실제 guard로 고정돼 있으므로 변경으로 명확히 남기고, 미부착 항목에서 바로 부착하는 경로가 필요합니다. [v1 guard:255](references/v1@b421c977/tests/test_skill_catalog.py:255)
- **#166 변경 방향도 타당하지만 범위가 불완전합니다.** 강등 폐지뿐 아니라 기존 **profile 선언 스킬의 예산 제외**도 바뀝니다. 처분표와 예산 fixture에서 따로 명시해야 합니다. [원장:225](references/v1@b421c977/regression-ledger/ledger.md:225)
- **#181 읽기 게이트 폐지는 타당합니다.** hook 없는 세션의 교착을 다시 만들지 않습니다. 다만 그 대신 `emitted`를 실제 로드 증명으로 과장해서는 안 됩니다. [hookless guard:297](references/v1@b421c977/tests/test_skill_use_evidence.py:297)
- **#233은 수정 후 채택입니다.** 모드→attach 전환은 가능하지만 필수 문서 전달·미선택 reference 검증까지 보존하거나 변경 사유를 적어야 합니다. 현재 대응표도 이 계약을 유지 대상으로 명시합니다. [v2-mapping.md:386](docs/regression-ledger/v2-mapping.md:386)

| 결정 | 판정 | 조건·이유 |
|---|---|---|
| D-S1 우선순위 | 수정 후 채택 | 팀 identity 명시, 개인 override 가시화, lock의 의존성 범위 정의 |
| D-S2 project 위치 | 채택 | R12 exclude 통합 필요 |
| D-S3 선언 파일 | 수정 후 채택 | 최신 R12 schema·policy 병합 규칙으로 통일 |
| D-S4 변경 확인 | 수정 후 채택 | 계획 digest 결속, 같은 변경의 중복 확인 제거 |
| D-S5 예산 기본값 | 수정 후 채택 | 잠정 바이트 한도로 한정; 최종 render 수용·실패 경로 추가 |
| D-S6 staging | 수정 후 채택 | 요청/설치 분리, CAS·취소·crash 복구·다중 run 규칙 필요 |
| D-S7 독자 변경 통제 | 수정 후 채택 | machine proof 없음은 유지; TTY·unbound principal과 승인 재사용 정의 |
| D-S8 개인 detach | 수정 후 채택 | dependency·routed 재부착을 숨기지 않고 최종 효과 표시 |
| D-S9 파생 export | 수정 후 채택 | 실행 metadata 제한, implicit 정책 충돌 시 export 생략 |
| D-S10 Pi 공유 위치 | 수정 후 채택 | 공유 사본의 정책·소유권·host별 읽기 계약 검증 후 확정 |
| D-S11 profile routing 병존 | 수정 후 채택 | 최종 집합·예산·detach·T에 일관되게 포함 |
| D-S12 선택기 1b | 채택 | crate 선택은 구현 시 확정 가능 |
| D-S13 서명 5단계 옵션 | 채택 | 1b 자료화 안전성은 별도로 먼저 완성 |
| D-S14 항상 배너 | 기각 | 상태 표시는 유지하되 변경 중심 배너로 대체 |
| D-S15 설치 등급 | 수정 후 채택 | 실제 설치는 유지; 활성 run 요청 기록 계약을 분리 |
| D-S16 1a 최소 범위 | 기각 | 현재 범위 축소와 사용자 경로 수용 기준 재편 필요 |
| D-S17 본문 1회·참조만 | 기각 | 출력 유실·압축 후 전달 보장을 충족하지 못함 |
| D-S18 의존성 자동 포함 | 수정 후 채택 | 순서·중복 제거·detach·lock·필수 문서 폐쇄 정의 |
| D-S19 팀 composition pin 인정 | 채택 | 명시적 팀 선택으로 인정 가능; 원칙 6의 default 승격과 구분 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).

대상: docs/design/proposals/skill-sources.md (r0 — 새 요구 R14: 팀 스킬·자체 스킬을 워크플로 노드(phase)에 넣고 빼기, LangGraph처럼 붙인 스킬은 제어기가 render에 결정적으로 주입, 로드 증명, 한눈에 보기, 명령어를 외우지 않는 UX).
사용자 요구 원문 취지: (1) "팀 스킬·자체 스킬을 넣고 빼기를 간편하게." (2) "v1은 폴더에 넣고 install 때 쓰거나 없으면 로컬 기본(클린 아키텍처)이 동작하게 했는데, 팀 스킬이 제대로 로드되는지 의문이었고 중복이 한눈에 안 보였다. LangGraph처럼 해당 phase에서 내 스킬·로컬·팀 스킬을 자유롭게 넣고 빼고, 로드할 것은 무조건 LLM에 전달되게." (3) "명령어를 다 외워야 하면 어렵다." 회사 동료들과 쓰는 프로덕트, Claude만이 아닌 여러 host.
근거: docs/design/agent-flow-v2-design.md(정본 최신), docs/design/proposals/*.md(multi-host·multi-work r1이 개정 중일 수 있음 — 최신본·HEAD 둘 다 참고), docs/regression-ledger/v2-mapping.md, /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장 skills-prompt·installer, skills/, tests; 읽기 전용, 실행·import 금지).

공격할 것:
1. 사용자 체감: 네 경로(대화·선택기·파일 편집·발견성)에서 실제로 "외울 필요 없이 넣고 빼기"가 되는가, 대화 경로의 확인 마찰, 동료 pull 뒤 같은 스킬 집합이 되는가, "제대로 로드됐나"를 사용자가 실제로 확인하는 경로.
2. 결정적 주입(K-S2)·로드 증명(`render.emitted`)이 INV-1·INV-2·원칙 1과 정합한가, 토큰 예산 초과=오류(K-S7)의 UX, host native skill과의 이중 로드·충돌(K-S8 export 사본), 프롬프트 캐시 친화(안정 prefix) 고려 여부.
3. 출처 계층·우선순위·shadowing·`lock`(K-S5)의 구멍, 팀 source 공급망(commit+트리 digest), 스킬 본문을 통한 프롬프트 주입, 스킬이 동반하는 실행 파일(4등급).
4. 원칙 6(default는 측정만)과 "항상 custom 배너"의 피로·무시, #109 변경(배치≠활성)·#166·#181·#233 처분의 정당성.
5. 활성 run 중 staging(D-S6), `af skill *` 설치 등급(D-S15)과 §15 install 차단·lifecycle 면제 4동사.
6. 1a 최소 범위(K-S15·D-S16)의 현실성, R12·R13과 겹치는 스키마(`team.yaml`, adapter `export_skills`)의 충돌, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄·URL) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(D-S1–D-S19)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
