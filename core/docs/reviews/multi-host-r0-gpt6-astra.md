# multi-host 제안 r0 적대적 리뷰 — GPT-6-astra (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/multi-host.md` r0. 처분은 r1 끝 처분표.

**r0는 그대로 채택하기 어렵습니다.** 코어의 결정성과 host 간 제품 동작의 동등성을 혼동하고 있으며, conformance가 그 차이를 증명하거나 반증할 수 있도록 정의되어 있지 않습니다. 특히 receipt 정규화, 팀 등록 파일, take-over는 구현 전에 계약을 수정해야 합니다.

파일 수정·참조 코드 실행·import는 하지 않았습니다. 아래는 설계와 원문 소스의 정적 검토 결과이며, 실 host 실행으로만 확인할 수 있는 내용은 `[추정]`으로 표시했습니다.

1. **high / K1·§2.2·§8 / usage를 gate와 무관하다고 선언하면 예산 계약과 충돌한다**

   **주장:** `cost.call`을 확정하는 host별 usage 차이는 예산 판단에 영향을 줄 수 있습니다. “usage는 완료 판정 무관”이라는 선언만으로 이 경로를 없앨 수 없습니다. 미관측 비용을 무시하면 예산을 과소 계산하고, `budget_unknown`으로 처리하면 관측 가능한 host와 진행 결과가 달라집니다.

   **근거:** [multi-host.md:14](docs/design/proposals/multi-host.md:14), [96](docs/design/proposals/multi-host.md:96), [404](docs/design/proposals/multi-host.md:404). 정본은 예산 초과를 `blocked(budget)`으로 처리하고, `budget_unknown`도 재평가형 차단으로 열거합니다([정본:556](docs/design/agent-flow-v2-design.md:556), [232](docs/design/agent-flow-v2-design.md:232)). 또한 Pi의 `collect_usage`를 “마지막 `message_update.usage`”로 정의했지만, 공식 문서는 이것이 **assistant response 하나의 누적값**이라고 설명합니다. 여러 응답으로 구성된 호출의 합계와 다릅니다([제안:140](docs/design/proposals/multi-host.md:140), [Pi JSON 문서](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/json.md)).

   **대안:** 비용 관측과 예산 집행의 관계를 명시하고 K1의 보장 범위를 수정하십시오. host 비용의 포함 범위, null 처리, 응답별 합산·중복 제거·중단 처리를 정하고, 예산 직전·초과·미관측을 C13에 넣어야 합니다.

2. **high / §2.3·C03·C04 / “같은 Decision”은 제안서 자신의 시나리오로 반증된다**

   **주장:** 같은 쓰기 시도에 full은 사전 차단 후 정상 진행하고, degraded는 실제 쓰기 후 drift로 차단됩니다. 파괴 명령이면 복구 불가능한 손실도 인정합니다. 이는 표시 한 줄이나 관측 밀도의 차이가 아닙니다.

   **근거:** 동일 Decision 보장은 [104](docs/design/proposals/multi-host.md:104), 반례는 [231–232](docs/design/proposals/multi-host.md:231)에 명시되어 있습니다. 따라서 L-D의 “blocked 사유 집합 동일”([221](docs/design/proposals/multi-host.md:221))과도 양립하지 않습니다.

   **대안:** 보장을 **동일한 신뢰 입력에 대한 판정 동등성**, **사전 보호 수준**, **완료 도달성**으로 분리하십시오. C03·C04는 보호 수준별 다른 결과를 검사하고, 동일한 사후 상태를 별도로 주입한 경우에만 drift 판정 동등성을 검사해야 합니다.

3. **high / §2.3·§4.3·D-H12 / degraded의 완료 도달성을 skill 안내에 의존하면서 `--bare`를 권장한다**

   **주장:** `--bare`에서는 entry skill 자체가 자동 로딩되지 않습니다. “매 턴 status”를 skill 본문에 넣는 것으로는 시작·압축 후 복구·recorder 호출을 보장하지 못합니다. R11에서 spec artifact만 수정하고 `spec confirm`을 누락하면 `wait(spec_delta_pending)`에 남는 경로도 C01–C18에 없습니다.

   **근거:** [113](docs/design/proposals/multi-host.md:113), [222](docs/design/proposals/multi-host.md:222), [327](docs/design/proposals/multi-host.md:327). 정본의 pending 전진 금지는 [358](docs/design/agent-flow-v2-design.md:358). Claude 공식 문서는 bare가 skill·CLAUDE.md 자동 발견을 생략하며, 구독 OAuth 인증도 사용하지 않는다고 명시합니다([headless 문서](https://code.claude.com/docs/en/headless#start-faster-with-bare-mode)).

   **대안:** bare용 초기 프롬프트·render 전달·인증 전제를 명시하십시오. L-H에는 압축 후 요구 변경→확인→recorder→재개를 포함하고, 완료율·영구 대기·수동 개입 횟수를 합격 조건으로 삼아야 합니다. 스크립트 agent의 done 도달만으로 실제 host의 도달성을 대신할 수 없습니다.

4. **high / §3.3 HostEvent / #327을 유지하는 데 필요한 정보를 정규화에서 버린다**

   **주장:** `HostEvent`에는 `tool_use_id`, 결과 출력 또는 추출된 receipt, Claude 성공 이벤트의 판별 정보가 없습니다. 그런데 Codex guidance는 tool call과 일회성 receipt의 결속을 요구하고, Claude는 exit code 없는 성공 이벤트를 보조 근거로 사용합니다. raw payload를 별도 우회 전달하면 “유일한 host→코어 입구” 계약이 깨집니다.

   **근거:** 스키마 [145–151](docs/design/proposals/multi-host.md:145), #327 유지 선언 [443](docs/design/proposals/multi-host.md:443). 원장은 session·tool call·argv·checkout·run·유효기간 결속을 요구합니다([원장:316](references/v1@b421c977/regression-ledger/ledger.md:316)). 실제 guard는 동시 호출의 identity 보존과 모호한 요청의 receipt 발급 금지를 검사합니다([test_host_continue_receipt.py:444](references/v1@b421c977/tests/test_host_continue_receipt.py:444)). Claude 보조 성공 판별은 [bind-host-worktree.py:35](references/v1@b421c977/hooks/bind-host-worktree.py:35)에 있습니다.

   **대안:** 관측 이벤트와 receipt 프로토콜 입력을 분리하거나, `call_id`·구조화된 receipt 후보·출처가 명시된 성공 관측을 계약에 추가하십시오. receipt의 유효성·단일 소비는 제어기가 판정하고, 성공 관측을 `exit_code=0`이나 완료 evidence로 승격하지 않아야 합니다.

5. **high / 정규화 규칙 1·7 / 요구한 바이트 동치가 #160·#196과 동시에 성립하지 않는다**

   **주장:** 같은 성공 명령에서도 Claude는 `exit_code=null`, OMP는 명시 성공 `0`입니다. 규칙 7은 `exit_code`를 비교에서 제외하지 않으므로 정상 구현도 실패합니다. `agent_id`와 `permission_mode` 역시 비교 대상에 남아 있습니다.

   **근거:** [154](docs/design/proposals/multi-host.md:154), [160](docs/design/proposals/multi-host.md:160). 원문 guard는 OMP 결과 `[0,7,9,null,null]`을 요구하고([test_installer_single_source.py:1045](references/v1@b421c977/tests/test_installer_single_source.py:1045)), 누락·bool exit code는 null이어야 합니다([test_record_command_run_hook.py:106](references/v1@b421c977/tests/test_record_command_run_hook.py:106)).

   **대안:** 공통 의미 필드의 동등성과 host별 관측 필드의 정확성을 따로 검사하십시오. #319의 명령 우선순위는 유지하되, 정보량이 다른 payload 전체에 바이트 동일성을 요구하지 않아야 합니다.

6. **high / §4.1·§4.3 / ledger 투영 digest와 L-H oracle이 아직 실행 가능한 명세가 아니다**

   **주장:** 마스킹 목록의 `…`는 구현자마다 달라질 수 있습니다. hook 레코드를 제거하면 뒤의 `seq`와 `inputs{type:seq}`·`facts[seq]` 참조가 달라지는데 재매핑 규칙이 없습니다. 반대로 비용·security digest를 지우면 실제 판정에 영향을 주는 차이를 숨길 수 있습니다. L-H의 정확한 타입·순서 동일성도 모델별 재시도·턴 수 차이를 처리하지 못합니다.

   **근거:** [224](docs/design/proposals/multi-host.md:224), [222](docs/design/proposals/multi-host.md:222), [252](docs/design/proposals/multi-host.md:252). 정본의 seq 참조·입력 결속은 [187](docs/design/agent-flow-v2-design.md:187)에 정의되어 있습니다.

   **대안:** 버전이 있는 투영 스키마, 식별자·참조 재매핑, 배열 순서, null/누락, 허용 반복 규칙을 정의하십시오. 예산·보안·tree evidence를 변조하면 반드시 실패하는 음성 대조군도 필요합니다. L-H는 필수 전이와 허용 반복을 검사하고, timeout·미완료·측정 불가를 결함과 구분해야 합니다.

7. **high / §4.4–4.6·D-H3·D-H14 / 호환 등급은 현재 기계적으로 산출할 수 없고 팀 강제 조건으로도 부적합하다**

   **주장:** full은 모든 optional capability 충족을 요구하지만 Claude는 optional인 PostToolUse exit code가 없다고 명시합니다. generic은 모든 역할의 required인 `cli_present`를 충족할 CLI가 없습니다. 예시는 정의에 없는 `unmeasured`도 사용합니다. 더구나 버전만으로는 같은 CLI의 `--bare`·trust 미부여·hooks 비활성을 구분할 수 없습니다.

   **근거:** [165–181](docs/design/proposals/multi-host.md:165), [256–269](docs/design/proposals/multi-host.md:256), “실행 여부 구분 불가” [102](docs/design/proposals/multi-host.md:102). 그런데 이 등급이 팀의 시작 거부 조건입니다([119](docs/design/proposals/multi-host.md:119)). Codex 공식 문서도 변경된 hook은 재신뢰 전까지 건너뛴다고 명시합니다([hook trust](https://learn.chatgpt.com/docs/hooks#review-and-trust-hooks)).

   **대안:** `지원 역할`, `측정 상태`, `이번 실행의 관측 상태`를 분리하십시오. 측정 키에 정확한 provider 버전·digest·실행 모드·adapter/fixture 버전을 넣고, 미래 버전 범위를 자동 측정 완료로 간주하지 않아야 합니다. 관측 카드에서 유도한 grade로 팀 정책을 강제하는 D-H14는 현 형태로 기각합니다.

8. **high / §5.1·D-H4 / 기계 로컬 등록 선언이 tracked 등록 파일 문제를 해결하지 않는다**

   **주장:** 이미 tracked인 `.claude/settings.json`은 `info/exclude`로 로컬화되지 않습니다. 절대 경로 managed 항목을 넣으면 동료의 정상 커밋이 내 integrity 기록과 충돌합니다. portable 등록을 1b로 미루면서 1a 팀 안정성을 주장할 수 없습니다.

   **근거:** [132](docs/design/proposals/multi-host.md:132), [291](docs/design/proposals/multi-host.md:291), [415](docs/design/proposals/multi-host.md:415). R13은 정확히 이 false block을 GM3/D-M3으로 식별하고 있습니다([multi-work.md:143](docs/design/proposals/multi-work.md:143), [326](docs/design/proposals/multi-work.md:326)). packaging도 기계별 절대 경로 등록을 유지합니다([packaging-install.md:279](docs/design/proposals/packaging-install.md:279)).

   **대안:** 1a에서 Claude의 로컬 등록 파일 또는 검증된 portable 등록 중 하나를 결정하십시오. 기존 tracked 등록의 처리·custom 항목 보존·양쪽 파일의 중복 등록까지 같은 설치 계약으로 닫아야 합니다.

9. **medium / D-H5 / exclude 수정안이 정본 v2.6의 커밋 대상과 기존 설치 마이그레이션을 놓쳤다**

   **주장:** 새 예외 목록에는 팀 파일·composition·node type만 있고, v2.6의 커밋 대상 `.agent-flow/spec.md`가 없습니다. 기존 `/.agent-flow/` 규칙이 남아 있으면 새 하위 예외를 추가해도 부모 제외 때문에 해결되지 않습니다.

   **근거:** [416](docs/design/proposals/multi-host.md:416). 정본은 spec artifact를 에이전트가 편집·커밋하고 PR에 포함하도록 정합니다([정본:318](docs/design/agent-flow-v2-design.md:318)). 기존 설치 패턴은 [packaging-install.md:153](docs/design/proposals/packaging-install.md:153). composition의 사용자 소유·source 기록은 [정본:405](docs/design/agent-flow-v2-design.md:405).

   **대안:** v2.6의 전체 tracked/runtime 경로 분류로 패턴을 다시 정하십시오. 기존 managed exclude 교체, 사용자 패턴 보존, 신규 spec의 일반 `git add`, compositions 재귀 파일을 guard로 검증해야 합니다.

10. **high / §5.3·D-H7 / take-over의 소유권·fencing·복구 계약이 R13과 다르다**

    **주장:** R12는 `attempt.taken_over`와 attempt 회전, R13은 `binding.takeover`와 hook의 receipt 소비를 정의합니다. hook 없는 generic에서는 후자가 완료되지 않습니다. R12는 session id가 null이어도 된다고 하면서 “다른 세션에 묶인 token”을 판별하는 방법을 정하지 않았습니다. `status`가 binding을 기록한다는 설명과 무쓰기라는 설명도 충돌합니다.

    **근거:** [112](docs/design/proposals/multi-host.md:112), [313](docs/design/proposals/multi-host.md:313), [321](docs/design/proposals/multi-host.md:321), [multi-work.md:138](docs/design/proposals/multi-work.md:138). INV-7은 귀속이 payload session id가 아니라 ws/attempt에서 유도되어야 한다고 정합니다([multi-work.md:213](docs/design/proposals/multi-work.md:213)).

    **대안:** 제어기가 수행하는 하나의 take-over 상태 전이로 통합하십시오. 소유권 식별자, 이전 token 폐기, 새 attempt 예약, binding 게시, crash 후 재개 순서와 retry 예산 소비 여부를 정해야 합니다. session id는 감사 필드로 남기고, generic도 hook 없이 같은 전이를 완료해야 합니다. 1단계에서는 옛 세션의 직접 파일 쓰기를 막지 못한다는 한계도 별도로 명시해야 합니다.

11. **high / §5.4 / clone당 활성 run 하나는 R13의 1a 요구와 정면충돌한다**

    **주장:** R12는 같은 clone의 두 번째 start를 거부하고 다중 run을 3단계 이후로 미룹니다. R13은 1a에 다중 run 선택·격리·복구를 포함합니다. 이는 구현 세부사항이 아니라 지원 범위 충돌입니다.

    **근거:** [multi-host.md:320](docs/design/proposals/multi-host.md:320), [multi-work.md:21](docs/design/proposals/multi-work.md:21), [135–144](docs/design/proposals/multi-work.md:135).

    **대안:** 동시성 계약은 R13 한 곳에서 소유하고 R12가 참조하도록 하십시오. clone당 단일 run을 유지하려면 R13의 해당 요구·시나리오·단계 결정을 명시적으로 변경해야 합니다.

12. **medium / §5.2·D-H6 / `min_version`은 팀의 동등한 실행 계약을 pin하지 못한다**

    **주장:** 같은 하한을 만족하는 서로 다른 kit가 서로 다른 adapter·내장 profile·conformance·판정 코드를 가질 수 있습니다. ledger schema N-1 호환은 파일 해석 호환이지 의미 동등성 증명이 아닙니다. 팀 profile보다 env가 우선하므로 팀 pin의 강제 범위도 불명확합니다.

    **근거:** [292](docs/design/proposals/multi-host.md:292), [300–308](docs/design/proposals/multi-host.md:300), [417](docs/design/proposals/multi-host.md:417).

    **대안:** 최소 버전과 재현용 pin을 구분하십시오. 팀이 exact kit/artifact 또는 검증된 호환 집합을 선택할 수 있게 하고, 실제 profile digest·최종 policy·override 출처를 기록해야 합니다. `policy_envelope`가 상한인지 기본값인지, CLI/env와의 충돌을 거부할지도 결정해야 합니다.

13. **high / §3.7·C09·D-H11 / 1a 완료 경로의 필수 reviewer 격리를 1b 검증에 의존시킨다**

    **주장:** 1a는 Claude·Codex reviewer와 hook 비활성을 요구하지만 Codex의 실제 비활성 방법은 미확정이고, 관련 smoke는 1b로 배치되어 있습니다. Codex를 안전하게 띄우지 못하면 C09가 요구하는 pool 구성으로 done을 보장할 수 없습니다.

    **근거:** [139](docs/design/proposals/multi-host.md:139), [176](docs/design/proposals/multi-host.md:176), [237](docs/design/proposals/multi-host.md:237), [356](docs/design/proposals/multi-host.md:356), [486](docs/design/proposals/multi-host.md:486). 독립 reviewer 2+와 격리는 정본의 필수 계약입니다([정본:320](docs/design/agent-flow-v2-design.md:320)).

    **대안:** Codex reviewer 격리 검증을 1a 실 provider done의 선행 조건으로 이동하십시오. user/project/plugin/managed hook과 지시 파일의 실제 비로딩을 검사하고, 미충족이면 해당 역할을 unavailable로 정직하게 표시해야 합니다. fixture reviewer 통과와 실 provider 제품 지원은 별도로 표기하십시오.

14. **medium / §0.1·§3.5·§12 / Codex의 인용 소스 자체를 잘못 요약했다**

    **주장:** “matcher 이벤트 9종이 PostModelRequest로 시작”, “UserPromptSubmit 미확인”은 인용된 커밋과 맞지 않습니다. 확인 가능한 사실을 추정으로 남겨 adapter 범위·render 채널 결정을 뒤로 미뤘습니다.

    **근거:** [제안:36](docs/design/proposals/multi-host.md:36), [486](docs/design/proposals/multi-host.md:486). 인용 커밋의 [`hooks/src/lib.rs:29`](https://github.com/openai/codex/blob/124e4e5/codex-rs/hooks/src/lib.rs#L29)는 전체 이벤트 14종에 `UserPromptSubmit`을 포함하며, matcher 9종의 네 번째는 `PreCompact`입니다. 공식 문서는 Codex PostToolUse exit 2가 code-mode의 nested promise를 거부할 수 있다고 설명합니다([Codex hooks](https://learn.chatgpt.com/docs/hooks#tool-calls-from-code-mode)). 따라서 post hook의 무조건 exit 0은 실제 제어 흐름 보존 계약입니다.

    **대안:** 외부 사실표를 커밋·버전별로 재작성하고, 문서 확인과 실행 확인을 분리하십시오. PostToolUse 실패·code-mode·중첩 호출을 conformance에 추가해야 합니다. Claude PreCompact `additionalContext` 재주입도 공식 지원 채널로 확인되지 않았으므로 `[추정]`으로 낮추고, SessionStart compact 경로와 구분해 실측해야 합니다([Claude context 출력 문서](https://code.claude.com/docs/en/hooks#add-context-for-claude)).

15. **high / §3.3 규칙 3·§4.6 / 실행되지 않은 hook은 `unrecognized_payload`를 남길 수 없다**

    **주장:** 새 tool 이름이 등록 matcher에 걸리지 않으면 `af hook` 자체가 호출되지 않습니다. 이 회귀는 payload 정규화 실패 감지로 발견되지 않습니다. OMP는 설치가 extension을 exclude하는 경로와 native discovery가 gitignore를 적용하는 경로도 충돌할 수 있습니다 `[추정]`.

    **근거:** [156](docs/design/proposals/multi-host.md:156), [277](docs/design/proposals/multi-host.md:277), [291](docs/design/proposals/multi-host.md:291). #195는 실제 셸 tool 이름의 누락 없는 matcher를 요구합니다([원장:107](references/v1@b421c977/regression-ledger/ledger.md:107)). OMP 공식 문서는 native extension 발견에 `gitignore: true`를 사용한다고 명시합니다([extension-loading.md](https://github.com/can1357/oh-my-pi/blob/main/docs/extension-loading.md)).

    **대안:** raw fixture 주입 외에 **설치→host 발견→matcher 실행→실제 spool 도착**을 검증하는 테스트가 필요합니다. host stream의 호출과 hook 관측을 가능한 범위에서 대조하고, 관측 부재를 성공으로 취급하지 않아야 합니다. OMP의 exclude/discovery 조합은 지원 버전에서 우선 실측하십시오.

16. **medium / §3.7·D-H13 / 확장 allowlist를 전체 실행 격리로 해석할 여지가 남아 있다**

    **주장:** OMP `--trusted-extension`은 다른 discovery subsystem을 끄지 않습니다. Pi `--no-approve` 역시 모든 프로젝트 입력의 비로딩을 뜻하지 않습니다. 이 플래그만으로 worker/reviewer 역할을 승인하면 실행 파일 4등급·자격증명 격리 검증이 빠집니다.

    **근거:** [212](docs/design/proposals/multi-host.md:212), [339](docs/design/proposals/multi-host.md:339). OMP 문서는 allowlist가 sandbox나 다른 discovery의 비활성 스위치가 아니라고 명시합니다([OMP loading](https://github.com/can1357/oh-my-pi/blob/main/docs/extension-loading.md)). Pi는 trust 거부 전 `sessionDir`을 읽고, AGENTS.md·CLAUDE.md는 trust와 무관하게 로딩한다고 명시합니다([Pi security](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/security.md)). 실행 경로 분류 요구는 [AGENTS.md:25](AGENTS.md:25).

    **대안:** D-H13의 역할 승격 조건에 확장뿐 아니라 MCP·설정·도구·자식 프로세스·provider 상태 경로를 포함하십시오. trust 파일 자동 수정이나 bypass 추가로 해결하지 말고, 필요한 통제를 실측하지 못하면 해당 역할을 지원하지 않아야 합니다.

17. **medium / §5.6·D-H10·D-H15 / 익명화 옵션과 실제 저장 필드가 일치하지 않는다**

    **주장:** `policy.audit.user=none`이어도 git email·transcript 절대 경로·session id·provider 경로가 남을 수 있습니다. `keys[]`도 임의 payload의 동적 키라면 사용자 데이터를 포함할 수 있으므로 “원문 0”만으로 비밀정보 비저장이 성립하지 않습니다.

    **근거:** [331–338](docs/design/proposals/multi-host.md:331), [277](docs/design/proposals/multi-host.md:277), [426](docs/design/proposals/multi-host.md:426). 정본은 audit 삭제 불가와 transcript 기본 export 제외를 정합니다([정본:492](docs/design/agent-flow-v2-design.md:492), [554](docs/design/agent-flow-v2-design.md:554)).

    **대안:** 익명화 적용 필드·수집 시점·export 기본값을 명시하십시오. 기본 감사 식별자는 가명화하고 원문 email/login/path는 명시 선택으로 제한하는 편이 일관됩니다. unknown payload는 허용된 구조 키 이름·타입·크기만 기록하고 임의 키의 원문 저장은 피해야 합니다.

18. **medium / §6·§11 / 1a 의존 순서와 원장 처분이 정본 v2.6에 재기준화되지 않았다**

    **주장:** “기반 4종”이라고 요약하지만 실제 1a에는 팀 validator·새 차단 사유·take-over·감사 스키마·L-H 골격·reviewer 격리까지 포함됩니다. 제시한 PR 순서는 정본 v2.6의 ledger-first 수직 경로와 다릅니다. #326도 대응표에서는 변경인데 제안서는 유지라고 적습니다.

    **근거:** [347–366](docs/design/proposals/multi-host.md:347), [444](docs/design/proposals/multi-host.md:444), [정본:670](docs/design/agent-flow-v2-design.md:670), [v2-mapping.md:143](docs/regression-ledger/v2-mapping.md:143). 새 host 추가 절차 자체도 adapter 외에 integrity·launcher probe·원장·정본 변경을 요구합니다([199–207](docs/design/proposals/multi-host.md:199)).

    **대안:** v2.6 기준 의존 그래프로 다시 나누십시오. `feat/1-host-adapter`에는 경계·정규화 타입·fixture 단위만 두고 전체 conformance는 ledger·설치·verify·review 뒤에 완성해야 합니다. “코어 변경 0”은 기존 역할 계약 안의 host에만 적용하십시오. #326은 완료 증거 자기신고 금지의 유지와 runner 구조 변경을 분리해 처분해야 합니다.

사전 차단 2규칙·lifecycle 4동사·`updatedInput` 금지·완료 evidence의 제어기 관측 원칙 자체는 유지할 수 있습니다. 위 문제를 해결하면서 새 사전 차단 규칙이나 `hook`/recorder 면제를 추가할 필요는 없습니다.

| 결정 | 판정 | 채택 조건 또는 사유 |
|---|---|---|
| D-H1 | 수정 후 채택 | `af-host` 경계 유지. receipt·호출 identity를 포함한 계약 완성 |
| D-H2 | 수정 후 채택 | generic 1a 포함. 동일 판정과 완료 도달성·보호 수준 분리 |
| D-H3 | 수정 후 채택 | 버전·digest·모드별 측정 상태와 현재 관측 상태 분리 |
| D-H4 | 수정 후 채택 | portable 옵션은 가능. 1a의 tracked 등록 false block부터 해결 |
| D-H5 | 수정 후 채택 | spec.md 포함, 기존 exclude 교체·사용자 패턴 보존 |
| D-H6 | 수정 후 채택 | 최소 버전과 재현용 kit/artifact pin 분리 |
| D-H7 | 수정 후 채택 | R13과 단일 take-over 계약, generic·null session·crash 복구 포함 |
| D-H8 | 채택 | 1단계 기계 간 run 이전 미지원 명시 |
| D-H9 | 수정 후 채택 | bare bootstrap·압축·R11 recorder·실제 hook 발견 시나리오 포함 |
| D-H10 | 수정 후 채택 | 익명화가 email·경로·session 참조·export까지 일관되게 적용 |
| D-H11 | 수정 후 채택 | Codex reviewer 격리 실측을 1a 실 provider 완료의 선행 조건으로 |
| D-H12 | 수정 후 채택 | 명시 프롬프트/render·인증·도구 차이를 갖춘 CI 경로로 제공 |
| D-H13 | 수정 후 채택 | 확장 allowlist 외 실행 표면·격리·4등급 검증 후 역할 승격 |
| D-H14 | 기각 | 관측 불가능한 실행 상태를 정적 grade로 강제할 수 없음 |
| D-H15 | 수정 후 채택 | 임의 키 원문 제외, 구조 allowlist·크기 제한·export 정책 명시 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).

대상: docs/design/proposals/multi-host.md (r0 — 새 요구 R12: Claude Code·Codex·OMP·Pi·기타 host에서 같은 워크플로가 같은 결과를 내고, 회사 동료들과 팀으로 안정적으로 쓰는 설계).
사용자 요구 원문 취지: "Claude 혹은 Codex, OMP, Pi 등 기타 여러 에이전트에서도 안정적으로 동작되게. 프로덕트 수준으로 회사 동료들과 사용할 것."
근거: docs/design/agent-flow-v2-design.md(정본 v2.6), docs/design/proposals/*.md(특히 packaging-install r1, multi-work r0 — R13과 겹치는 take-over·팀 등록 파일·동시 run), docs/regression-ledger/v2-mapping.md, /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·hooks·tests; 읽기 전용, 실행·import 금지). 외부 사실 주장(Claude hooks payload, Codex hooks·trust, OMP, Pi)은 제안서가 인용한 URL·소스를 확인 가능하면 확인하고, 불가하면 `[추정]`으로 표시.

공격할 것:
1. "정확성은 host에 없다"(K1)가 실제로 성립하는가 — host 차이가 Decision에 새는 경로(usage 수집 차이 → 예산 blocked, render 미주입 → 에이전트가 recorder를 못 부름 → wait, reviewer launcher host 의존, Codex PostToolUse 등). degraded mode에서 사용자가 체감하는 품질 저하가 "run 허용 불변"으로 덮이는가.
2. adapter 계약·HostEvent 정규화 7규칙이 원장 계약(#195·#196·#160·#203·#319·#327·#328·#326)과 정합한가, 새 host 추가 절차가 실제로 adapter+fixture+conformance만으로 닫히는가.
3. conformance L-D/L-H 판정이 기계적으로 가능한가(host-불변 ledger 투영 digest의 정의), 등급 산출·`assets/conformance.json` 내장이 stale해지는 문제, host 버전 회귀 감지 현실성.
4. 팀 사용: 팀 pin 파일·exclude 패턴(D-H5)과 정본 §10.4·R13 D-M3(공유 등록 파일 false block)의 충돌, `kit.min_version`, 동료 간 다른 kit/host 버전, take-over(D-H7, R13 INV-7과 중복·모순 여부), 감사 필드의 개인정보.
5. AGENTS.md 위반(lifecycle 면제 4동사, 사전 차단 2규칙, 자기 신고 증거, 실행 파일 4등급 — provider CLI·host 설정 비조작), 공격면(host별 hook 우회·payload 위조·`--bare`·trust 조작).
6. 1a 범위(host 중립 기반 4종 + `feat/1-host-adapter` PR)의 현실성, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄·URL) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(D-H1–D-H15)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
