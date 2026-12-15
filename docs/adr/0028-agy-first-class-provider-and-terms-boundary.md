# ADR-0028: agy 1급 프로바이더 편입과 약관 경계

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05 (2026-12-06 개정: §26.7 T4 opt-in 예외 및 Class B B9 추가)
- **적용 범위**: `server-rs` (`af-desk-server`, `af-desk-db`), GPUI·Web의 시작 창·리뷰 패널·계정 전환 설정/UI(`desk-protocol`, `desk-gpui`, `app/packages/contracts`, `app/apps/web`), 모바일 설정(`mobile` Android·iOS), `af` 코어와의 계약(`CONTRACTS.md` §3.4, §14, §18.1, §26.2, §26.6, §26.7)
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0011`](0011-agy-routing-through-per-turn-desk-mcp-tools.md), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0024`](0024-scoped-bot-workspace-write.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md)
- **설계 근거**: `design/SPEC/notes/agy-integration-tos-2026-12.md` (결정 기록 §17)

**결정 한 줄:** `agy`를 `claude`, `codex`와 같은 급의 프로바이더로 두고 코딩 워커, 리뷰어, 봇, 세션에 쓰되, 모든 에이전트 실행은 수정하지 않은 `agy acp` 한 경로로 하고, 약관이 금지한 자격 증명의 런타임 밖 사용, 모델 프록시, 이용권 공유는 코드와 CI 검사로 막는다.

---

## 1. 배경 및 문제

- Antigravity 추가 약관 6절은 수정하지 않은 하네스를 지원 인터페이스(ACP로 씌운 UI, 다른 하네스의 도구나 하위 에이전트 호출, 헤드리스 모드)로 실행하는 것을 허용하고, 자격 증명을 런타임 밖에서 쓰는 것, 모델 프록시로 쓰는 것, 개인 이용권을 여러 사용자가 나눠 쓰는 것을 금지한다(2026-12-05 조회).
- 사용자는 `claude`, `codex`, `agy` 셋을 같은 급으로 쓰고 역할마다 프로바이더와 모델을 고르기를 요구했다. 이전 계약은 `af` 코딩 워커와 리뷰어를 `claude`, `codex`로 닫았다(ADR-0002 C-2).
- `agy`에는 hook과 세션 저장을 끄는 플래그가 없고, 로그인은 키체인이나 HOME 아래 파일에 있어 새 HOME으로 옮길 수 없다.

## 2. 핵심 결정

### 2.1 실행 경로 (`Class A`)

1. `agy`의 에이전트 실행은 `agy acp` 하나다. Desk 세션과 봇은 `af-desk-server`의 ACP 클라이언트가, `af` 코딩 워커와 리뷰어는 `af` 코어의 관리형 ACP 런처가 띄운다. Desk는 `af` run의 워커나 리뷰어를 직접 띄우지 않는다.
2. `agy -p`는 제품의 에이전트 실행에 쓰지 않는다. 권한 요청에 답할 길이 없어 ADR-0024의 방어를 걸 수 없기 때문이다.
3. 로그인과 사용량 확인은 `agy usage --json`으로 한다. 수동 새로 고침과 300초 캐시로만 부른다. 이 해석기는 `Class B`다.

### 2.2 개방 조건

1. `af` 코딩 워커: `af start --provider agy --managed`로만 연다. `af` 정본 §33.15의 M-11·M-12·M-13 기록과 kit 능력 표지 `afdesk/7`이 조건이다.
2. `af` 리뷰어: ACP 런처, OS 샌드박스의 리뷰어 프로필, 호출한 사람의 HOME을 그대로 쓰는 예외로 넣는다. 설계 근거 문서의 측정 R-1~R-6 기록과 `afdesk/8`이 조건이다. 그 전에는 풀 밖이다.
3. 인증은 옮기지 않는다. 격리 HOME으로 로그인 파일이나 토큰을 복사하는 길을 두지 않는다.

### 2.3 독립성과 배정

1. 같은 프로바이더의 모델 둘, 계정 둘은 독립 리뷰어 하나다. agy 리뷰어 슬롯의 모델은 `gemini-` 접두만 받는다.
2. 프로필에 리뷰어 선언이 없고 독립 단위가 셋이면, 그 run의 워커 프로바이더를 맨 뒤로 보낸 순서에서 앞의 둘만 띄운다.
3. 역할마다의 프로바이더와 모델은 `af`가 정한다(`af start --provider`·`--model`, 프로필의 `execution.reviewers`). Desk는 고르는 화면과 전달만 맡는다.

### 2.4 약관 불변식 (`Class A`)

아래 표는 설계 근거 문서 §8의 T1~T6에서 옮겼다. 표 안의 절 번호와 `[제안]`, `[결정 n]`, `[미확인]` 표시는 그 문서의 것이다. 구독 로그인 프로바이더의 소유자 전용 실행과 계정 전환 규칙(기본 금지 및 프로바이더별 소유자 opt-in 예외)은 `CONTRACTS.md` §26.7이 정본이다. §26.7은 Desk가 띄우는 턴에만 적용하고 `af` 워커와 리뷰어의 규칙(`CONTRACTS.md` §3.4, §5.3)은 바꾸지 않는다. 실행 방식(공식 인터페이스로만 부르기, 자격 증명을 읽지 않기, 응답 글로 다음 실행을 정하지 않기)은 `agy`에만 적용하고, `claude`, `codex`의 응답 태그 경로(ADR-0011)는 대상이 아니다. 2026-12-15(`#1386`·`#1394`)에 `CONTRACTS.md` §26.6이 소유자 API 키로 공급사 API를 직접 부르는 직접 API 런타임을 더했다. 이 경계는 구독 로그인 경계와 섞지 않는다. T4의 `subscription_owner_only_required`와 구독 계정 전환 규칙은 구독 로그인 프로바이더에만 적용하고, 직접 API 턴은 별도 코드 `direct_api_owner_only_required`(§26.7)로 소유자 전용을 닫으며 구독 로그인이나 `agy`의 다른 로그인 방식으로 표시하지 않는다.

| # | 불변식 (약관 조항) | 구조 | 검사 |
|---|---|---|---|
| T1 | 토큰과 로그인 파일을 읽지도 옮기지도 복사하지도 않는다 (a) | Desk는 agy 디렉터리에 `exists()`만 부른다(`agy_account.rs:24-26`). 자식에 넘기는 환경은 닫힌 목록이다(`agy_acp.rs:38-46`). af는 허용 목록 환경만 넘긴다(`af:crates/af-host/src/agy_acp.rs:117-140`) | 새 규칙 `agy-no-credential-io` `[제안]`: `server-rs/crates/**`에서 `.gemini`나 `antigravity-cli`가 든 경로에 파일 읽기, 복사, 이름 바꾸기 호출이 있으면 실패. 키체인 조회 API와 `security` 명령 호출도 실패. 허용 목록은 `is_agy_dir_initialized` 하나. 기존 시험 `agy_acp.rs:3293`(환경 제거와 `AGY_HOME` 보존) |
| T2 | 수정하지 않은 실행 파일을 공식 인터페이스로만 부른다 (b) | agy를 띄우는 argv를 한 곳에서만 만든다(§11.2로 중복을 지운 뒤). 하위 명령은 `acp`, `usage`, `models`, `conversations`, `--version`으로 닫는다. Google의 엔드포인트를 Desk가 직접 부르지 않는다 | 새 규칙 `agy-argv-allowlist` `[제안]`: agy 실행 파일을 띄우는 곳이 허용된 모듈 밖에 있으면 실패. 금지 플래그가 소스에 있으면 실패: `--dangerously-skip-permissions`, `--override_user_agent_name`, `--cloud_code_endpoint`, `--use_stubby_auth`, `--worker`, `--remote-agent`, `--remote-control`, `--json-schema`. af는 kit CI의 금지 플래그 시험이 이미 있다(`af:crates/af-host/src/agy_acp.rs:33-46`, `:83-113`) |
| T3 | agy를 모델 프록시로 쓰지 않는다 (b) | agy 턴의 응답 글로 위임이나 다음 봇을 정하지 않는다. 결정은 MCP 도구 호출로만 받는다(ADR-0011). 한 번 묻고 글만 받는 호출은 agy에 없다(`providers/agy.rs:104`). Desk의 HTTP API와 `/mcp`는 agy를 "프롬프트를 넣으면 글이 나오는 모델"로 밖에 내주지 않는다. af는 핵심 도구를 끄지 않고 `--json-schema`를 쓰지 않는다(정본 `:671`) | `tests/provider_conformance.rs`에 줄을 더한다 `[제안]`: agy의 `text_only_one_shot`이 거짓이고, agy 응답에 태그가 있어도 위임과 전달이 일어나지 않는다. 새 규칙 `agy-no-text-driven-loop` `[제안]`: `parse_subagent_plan`, `parse_room_response`를 부르는 곳이 agy 분기에 닿으면 실패 |
| T4 | 한 사람의 구독을 여러 사람에게 내주지 않고, 동종 프로바이더 계정 자동 전환은 기본 금지한다 (c) | (1) 구독 봇의 채널 바인딩은 소유자 전용(§1.2). (2) 실행 시점에도 본다 `[결정 5]`: 턴을 시작한 쪽이 소유자가 아니면 구독 로그인 계정으로 풀리지 않고 `subscription_owner_only_required`로 끝난다. 대상은 채널로 들어온 다른 사람의 메시지와 소유자 승인이 없는 외부 이벤트다. (3) 원격과 모바일: LAN 비밀번호 방식은 꺼져 있고, 헤드리스 호스트의 진입은 소유자가 짝지은 기기 세션뿐이다(계약 §7.6). 초대나 팀 공유 기능을 구독 프로바이더에 잇지 않는다. (4) 같은 프로바이더(`claude`, `codex`, `agy`)의 구독 계정 사이 자동 전환은 기본 금지한다(`settings.providers.accountFailover.<provider>.autoSwitchOnLimit`, 기본값 `false`). 소유자가 설정 또는 한도 모달의 "다음에 묻지 않기"로 해당 프로바이더의 opt-in을 명시적으로 켠 경우에만, 소유자 본인이 등록한 백업 계정 순서에 따라 한도 오류 시 자동 전환하고 사용자에게 알린다. 인증 오류에는 전환하지 않으며, 모든 백업 계정이 한도에 걸리면 반복·대기 없이 즉시 중단하고 모달을 띄운다. 전환 뒤 이어가기는 기존 Desk DB 인계 및 `AccountChanged` 구조화 재시드만 쓰며 CLI 대화 파일이나 자격 증명 파일은 읽거나 복사하지 않는다(T1 유지). 봇 페일오버(`bot_chat_runner.rs`)도 같은 프로바이더별 opt-in 관문을 따른다. 1차 적용에서 자동 전환 예외는 Desk 세션과 1:1 봇 턴에만 적용하며, 룸 턴에는 자동 전환을 넣지 않고 기존 무전환 동작과 §26.7 불변식을 유지한다. 설정 저장·검증은 서버(`af-desk-db`, `af-desk-server`)가 단일 진실 공급원으로 집행하며 GPUI·Web·모바일(Android·iOS) 클라이언트는 서버 설정 API를 통해서만 읽고 쓴다(클라이언트 이중 코어 금지). (5) af: agy 실행은 호출한 사람의 로그인만 쓰고 주체가 `ci`면 거절한다(정본 `:671`의 규범 줄을 코드 검사로) | DB 시험(이미 있음). 실행 시점 시험 `[결정 5]`: 소유자가 아닌 발신자의 채널 메시지가 agy 구독 봇을 깨우지 못한다. 사용량 원장에 시작한 쪽의 종류를 적고 `[제안]`, "agy 구독 행 가운데 소유자가 아닌 것 0건"을 시험으로 고정한다. 자동 전환 opt-in 관문 시험(세션·봇 공통): (a) opt-in OFF(기본값)일 때 한도 오류 또는 `primary_limited` 상태에서 같은 프로바이더의 다른 구독 계정 호출 0건(관문을 제거하면 시험이 즉시 실패해야 함), (b) opt-in ON일 때 백업 순서대로 전환·알림 발행, (c) 모든 백업 계정이 한도 도달 시 루프·대기 0회 및 모달 전환, (d) 인증 오류 시 opt-in ON이어도 다른 계정 미호출 |
| T5 | 자동 호출을 묶는다 | `agy usage`는 수동과 300초 캐시(§7.1). 모델 목록은 수동. 자동 갱신은 상수로 끈다(`agy_acp.rs:46`) | 프로브가 캐시 수명 안에서 한 번만 실행된다는 시험(가짜 `agy`의 호출 횟수 파일) |
| T6 | 정체를 속이지 않는다 | `clientInfo`는 `agentflow-desk`(`agy_acp.rs:51-53`), af는 `agentflow` | 상수 시험. `--override_user_agent_name` 금지(T2) |

## 3. 대안 및 영향 비교

아래 표는 설계 근거 문서 §3의 표(안 A, B, C, D)에서 옮겼다. 표 안의 절 번호와 표시는 그 문서의 것이다.

| 안 | 닿는 범위 | 장점 | 단점 | 요구 충족 |
|---|---|---|---|---|
| **A. 지금대로** (Desk는 `agy acp`, af는 `claude`, `codex`만) | 없음 | 코드와 계약 변경 0. 관측된 세 사례와 같은 경로 `[인계]` | agy가 af 코딩과 af 리뷰를 맡지 못한다 | **못 한다** |
| **B. 전부 `agy -p`로** | `agy_acp.rs`(7,362줄), `providers/agy.rs`, `agy_routing.rs`, ADR-0011, ADR-0024 | 실행기가 단순해진다. `--settings`로 세션 한정 설정을 줄 수 있다 | 권한 요청에 답할 길이 없어 ADR-0024의 방어 (2)와 (3)이 사라진다(`agy_acp.rs:994-1033`, `:2741-2813`가 기대는 왕복이 `-p`에는 없다). 도구가 거절돼도 종료 코드 0으로 끝날 수 있다(`native-cli-mobile-evidence.md` A3, 2026-11-22 문서 근거). af 코어의 결정(정본 `:408`)과 어긋난다. 채택 사례 0 `[인계]` | 코딩은 되지만 안전 장치를 잃는다 |
| **C. 섞어 쓰기** (세션과 봇은 `acp`, 리뷰어와 하위 에이전트는 `-p`) | C-1: `REVIEW.md`, `providers/agy.rs`. C-2: af 코어 리뷰 경로와 계약 | Desk 기능을 잃지 않는다. 리뷰어 실행기가 `claude`, `codex`의 `-p` 실행기와 모양이 같다 | 같은 실행 파일에 경로가 둘이다. af 코어에는 ACP 런처가 이미 있어 `-p` 리뷰어 실행기는 두 번째 구현이 된다. `-p`의 읽기 전용은 `--mode plan`, `--sandbox`, `--settings`의 조합에 기대는데 셋의 병합 동작이 `[미확인]`이고 실패가 조용하다. 코딩 워커는 여전히 없다 | 리뷰만 채운다 |
| **D. ACP 한 경로, 실행 주체는 둘 (확정)** | Desk: `providers/agy.rs` 두 필드, 프로브, 검사 규칙. af: 배선, 상수 전환, 리뷰어 프로필, pin. 계약: ADR-0002 C-2와 `CONTRACTS.md` 네 절 | 요구를 전부 채운다. 방어 장치(권한 왕복, OS 샌드박스, 그룹 정지)가 워커와 리뷰어에 같은 코드로 걸린다. af 코어에 병합된 런처와 가짜 상대 시험을 그대로 쓴다. Desk에 두 번째 코딩 실행기를 만들지 않는다 | 사람 측정이 선행 조건이다(M-11, M-12, M-13, R-1~R-6). 계약 개정이 두 저장소에 걸친다. macOS의 관리형 워커는 agy가 처음이라 화면의 진행 표시를 새로 확인해야 한다 `[미확인]` | **충족** |

## 4. Class A/B 경계 및 Unship 조건

아래 두 표(Class A 6행, Class B의 B1~B8과 Unship 트리거)는 설계 근거 문서 §9에서 옮겼으며, 2026-12-06 개정(`s26-7-amendment` 안 1)으로 Class A 4행 보강과 Class B `B9`를 더했다. 표 안의 절 번호는 그 문서의 것이다.

**Class A (영구).** 모델이나 CLI가 좋아져도 그대로 둔다.

| 대상 | 위치 |
|---|---|
| ADR-0024의 권한 해석, 3중 방어, 작업 폴더 격리, 단일 쓰기 잠금 | `providers/agy.rs:115-128`, `agy_acp.rs:945-1057`, `:2741-2813` (ADR-0024 §4가 이미 A로 분류) |
| 닫힌 argv와 환경 목록, 정직한 `clientInfo` (T1, T2, T6) | `agy_acp.rs:36-53`, 새 검사 규칙 |
| 응답 글로 실행을 정하지 않는 규칙 (T3) | ADR-0011, `agy_routing.rs` |
| 구독 프로바이더의 소유자 전용 실행, 프로바이더별 계정 자동 전환 opt-in 관문(기본 OFF)·소진 시 즉시 중단·CLI 파일 비접근 (T4, T1) | `af-desk-db/src/write_bots.rs:1457-1499`, `af-desk-db/src/settings.rs`, `session_runner.rs`, `bot_chat_runner.rs:3572,4486,4699,5132` |
| af의 OS 샌드박스 프로필, 호출자 HOME의 열거 집합, 그룹 정지, 빌드 게이트 | af 코어 (정본 §8.1) |
| 기능 표지의 관문과 거절 응답 | ADR-0027 §3 |

**Class B (지울 수 있음).**

| # | 대상 | 꺼졌을 때 | Unship 트리거 |
|---|---|---|---|
| B1 | 리뷰어의 "부모 디렉터리 `cwd`" 배치 (§6 ①의 2) | agy 리뷰어가 풀 밖으로 나간다(닫는 쪽) | agy에 hook, 규칙, 스킬, MCP를 끄는 플래그가 생기고 측정으로 확인되면 그 플래그로 바꾼다 |
| B2 | 끝난 뒤 `agy conversations clean` 정리 (§5 W2, §6 ②) | 대화가 남는다. 판정과 완료에는 영향 없음 | `agy acp`에 저장을 끄는 플래그가 생기면 지운다 |
| B3 | `agy usage --json` 출력 해석 (§7.1) | `logged_in: None`으로 돌아간다 | agy가 인증 상태를 문서화된 방식(ACP `initialize`의 필드나 전용 상태 명령)으로 알리면 바꾼다. 또는 출력 형식이 두 번 연속 깨지면 다시 본다 |
| B4 | agy 오류 글의 문구 분류 (`agy_acp.rs:380-422`, 기존) | 분류가 일반 실패로 뭉친다 | ACP가 구조화된 오류 코드를 주면(M-11, M-17) 지운다 |
| B5 | Desk의 `--process-per-session` | 한 프로세스가 세션을 맡는다 | M-12에서 유무에 따른 후손 정리 차이가 없으면 뺀다 |
| B6 | 역할 배정의 미리 채운 조합 (§4.3) | 조합 버튼이 사라진다. 직접 고르기는 남는다 | 정기 점검(ADR-0023 §2.5)마다 지난 30일에 시작한 run 가운데 미리 채운 조합을 고치지 않고 그대로 쓴 비율을 잰다(조합 id는 D-O1, D-O2가 시작 기록에 남긴다). 이 비율이 10% 미만이면 지운다. af가 배정 권고를 스스로 내면 비율과 상관없이 지운다 |
| B7 | 리뷰어 모델의 `gemini-` 접두 제한 (§4.4) | agy 리뷰어가 풀 밖으로 나간다(닫는 쪽) | ACP가 모델의 계열을 알려 주면 그 값으로 독립성을 계산한다 |
| B8 | 워커 프로바이더를 뒤로 보내는 기본 슬롯 순서 (§4.4) | 풀 순서 그대로 앞의 2개 | R 계열 측정이나 30일 사용 자료에서 슬롯 순서에 따른 리뷰 품질 차이가 기준 안이면(슬롯별 `request-changes` 비율의 차이가 5%p 미만이고, 승인 뒤 다시 연 run 수의 차이가 ±1 이내) 기본 순서를 지우고, 풀 안의 프로바이더를 run마다 돌려 쓰는 순서(round-robin)로 바꾼다 |
| B9 | 프로바이더별 복수 구독 계정 백업 전환 보조 하네스 (`s26-7-amendment`, 1차 Desk 세션·1:1 봇 대상, 룸 자동 전환 제외): (1) 단일 경계 모듈(PR 2 `af-desk-server/src/account_failover.rs`)에 격리된 `backupAccountIds` 순환·후보 필터링·다음 계정 선정, (2) 한도 모달 사전 선택·"다음에 묻지 않기" 편의·토스트 및 백업 순서/opt-in 설정 UI(GPUI `provider_accounts_view.rs`·`limit_switch_modal.rs`·`failover_toast.rs`, Web `app/apps/web/src/components/settings/`·모달·토스트, 모바일 `mobile` Android `SettingsScreens.kt`·iOS `SettingsViews.swift`; 검증은 서버 단일 경로, 클라이언트 이중 코어 금지), (3) 공식 출처(`rate_limit_windows`, `codex app-server` `account/rateLimits/read`, 활성화 시 `agy usage --json`) 기반 잔여 한도 정렬·배지 표시 | `AFDESK_B_OFF=1`이면 자동 백업 순환을 건너뛰고 기존 한도 오류 + 수동 한도 모달로 안전 복귀하며, 사전 선택·자동 전환 체크박스를 숨기고, 잔여량 정렬·표시를 생략해 등록된 백업 순서만 표시한다(Class A 기본 OFF opt-in 관문·소유자 전용·자격 증명 비접근·소진 시 즉시 중단은 유지) | (1) **CLI 네이티브 대체:** `claude`, `codex`, `agy` 중 어느 프로바이더 공식 CLI가 자체 복수 계정 풀·자동 한도 전환 또는 공식 통합 할당량 관리 기능을 제공하고 실측으로 확인되면, 해당 프로바이더의 Desk 측 Class B 순환·정렬 로직을 단일 경계 모듈에서 제거한다. (2) **주기 점검 사용 근거 미달 (`ADR-0023`, 3~6개월 또는 메이저 CLI 출시 시):** `autoSwitchOnLimit: true`가 켜진 환경에서 최근 30일 이상 한도 도달 노출이 있었으나 동종 프로바이더 백업 전환 발동이 0건이거나, 한도 모달의 사전 선택 백업을 사용자가 수정 없이 수락한 비율이 10% 미만이면(유효 노출 확인 후) 사람 승인을 거쳐 해당 Class B UI·순환 하네스를 삭제한다. (3) **약관·정책 차단:** 프로바이더 공식 약관이나 CLI 정책이 단일 소유자의 복수 구독 계정 전환을 명시적으로 차단하면, 해당 프로바이더의 Class B 순환 로직을 즉시 제거하고 Class A opt-in 관문을 영구 `false`로 닫는다(코어 상태 기계 변경 없음). |
