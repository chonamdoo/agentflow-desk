# ADR-0028: agy 1급 프로바이더 편입과 약관 경계

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05 (2026-12-06 개정: §26.7 T4 opt-in 예외 및 Class B B9 추가; 2026-12-20 개정: `#1982` 구독 계정 자동 전환 전면 금지 및 Class B B9 자동 순환 하네스 Unship 반영; 2026-12-23 개정: `#2588` 로그인 폴더의 위치 확인만 허용; 2026-12-26 개정: D20 S0 원클릭 공식 CLI 로그인 세션 계약 및 전 제공자×N · 향후 제공자/모델 동일 능력 표 규칙; 2026-12-27 개정: 소유자 승인 옵션 A `B9-optin` 명시적 소유자 옵트인 N-계정 자동 순환 및 `agy 1.6.4` 격리 `HOME` 실측 기록; 2027-01-01 개정: `#4943` 화면에 보일 짧은 글만 T3의 예외로 허용; 2027-01-02 개정: `#5111` 승인 거절 뒤 빈 `end_turn`을 실패로 적는 Class B B11 추가)
- **적용 범위**: `server-rs` (`af-protocol`, `af-desk-server`, `af-desk-db`), GPUI·Web의 시작 창·리뷰 패널·계정 전환 설정/UI(`desk-protocol`, `desk-gpui`, `app/packages/contracts`, `app/apps/web`), 모바일 설정(`mobile` Android·iOS), 공용 fixture(`design/fixtures/provider-login/v1/`), `af` 코어와의 계약(`CONTRACTS.md` §3.4, §7.6, §14, §18.1, §26.2, §26.6, §26.7, §28)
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

1. `af` 코딩 워커: `af start --provider agy --managed`로만 연다. `af` 정본 §33.15의 M-11·M-12·M-13 기록과 kit 능력 표지 `afdesk/7`이 조건이다. (2026-12-22: 표지는 `CONTRACTS.md` §53.4의 `afdesk/10`과 `enabled`·`measured` 값이 대신한다. 조건의 뜻은 같다.)
2. `af` 리뷰어: ACP 런처, OS 샌드박스의 리뷰어 프로필, 호출한 사람의 HOME을 그대로 쓰는 예외로 넣는다. 설계 근거 문서의 측정 R-1~R-6 기록과 `afdesk/8`이 조건이다. 그 전에는 풀 밖이다.
3. 인증은 옮기지 않는다. 격리 HOME으로 로그인 파일이나 토큰을 복사하는 길을 두지 않는다.

### 2.3 독립성과 배정

1. 같은 프로바이더의 모델 둘, 계정 둘은 독립 리뷰어 하나다. agy 리뷰어 슬롯의 모델은 `gemini-` 접두만 받는다.
2. 프로필에 리뷰어 선언이 없고 독립 단위가 셋이면, 그 run의 워커 프로바이더를 맨 뒤로 보낸 순서에서 앞의 둘만 띄운다.
3. 역할마다의 프로바이더와 모델은 `af`가 정한다(`af start --provider`·`--model`, 프로필의 `execution.reviewers`). Desk는 고르는 화면과 전달만 맡는다.

### 2.4 약관 불변식 (`Class A`)

아래 표는 설계 근거 문서 §8의 T1~T6에서 옮겼다. 표 안의 절 번호와 `[제안]`, `[결정 n]`, `[미확인]` 표시는 그 문서의 것이다. 구독 로그인 프로바이더의 소유자 전용 실행과 계정 전환 규칙(구독 계정 자동 전환·순환 전면 금지, 신원·격리 검증, 수동 전환 및 구형 opt-in 설정 무효화)은 `CONTRACTS.md` §26.7이 정본이다(`#1982`). §26.7은 Desk가 띄우는 턴에만 적용하고 `af` 워커와 리뷰어의 규칙(`CONTRACTS.md` §3.4, §5.3)은 바꾸지 않는다. 실행 방식(공식 인터페이스로만 부르기, 자격 증명을 읽지 않기, 응답 글로 다음 실행을 정하지 않기)은 `agy`에만 적용하고, `claude`, `codex`의 응답 태그 경로(ADR-0011)는 대상이 아니다. 2026-12-15(`#1386`·`#1394`)에 `CONTRACTS.md` §26.6이 소유자 API 키로 공급사 API를 직접 부르는 직접 API 런타임을 더했다. 이 경계는 구독 로그인 경계와 섞지 않는다. T4의 `subscription_owner_only_required`와 구독 계정 전환 규칙은 구독 로그인 프로바이더에만 적용하고, 직접 API 턴은 별도 코드 `direct_api_owner_only_required`(§26.7)로 소유자 전용을 닫으며 구독 로그인이나 `agy`의 다른 로그인 방식으로 표시하지 않는다.

| # | 불변식 (약관 조항) | 구조 | 검사 |
|---|---|---|---|
| T1 | 토큰과 로그인 파일을 읽지도 옮기지도 복사하지도 않는다 (a) | Desk는 agy 디렉터리에 `exists()`를 부르고(`agy_account.rs:24-26`) 로그인 폴더의 위치만 확인한다(표 아래 `#2588`). 자식에 넘기는 환경은 닫힌 목록이다(`agy_acp.rs:38-46`). af는 허용 목록 환경만 넘긴다(`af:crates/af-host/src/agy_acp.rs:117-140`) | 새 규칙 `agy-no-credential-io` `[제안]`: `server-rs/crates/**`에서 `.gemini`나 `antigravity-cli`가 든 경로에 파일 읽기, 복사, 이름 바꾸기 호출이 있으면 실패. 키체인 조회 API와 `security` 명령 호출도 실패. 허용 목록은 `is_agy_dir_initialized` 하나. 기존 시험 `agy_acp.rs:3293`(환경 제거와 `AGY_HOME` 보존) |
| T2 | 수정하지 않은 실행 파일을 공식 인터페이스로만 부른다 (b) | agy를 띄우는 argv를 한 곳에서만 만든다(§11.2로 중복을 지운 뒤). 하위 명령은 `acp`, `usage`, `models`, `conversations`, `--version`으로 닫는다. Google의 엔드포인트를 Desk가 직접 부르지 않는다 | 새 규칙 `agy-argv-allowlist` `[제안]`: agy 실행 파일을 띄우는 곳이 허용된 모듈 밖에 있으면 실패. 금지 플래그가 소스에 있으면 실패: `--dangerously-skip-permissions`, `--override_user_agent_name`, `--cloud_code_endpoint`, `--use_stubby_auth`, `--worker`, `--remote-agent`, `--remote-control`, `--json-schema`. af는 kit CI의 금지 플래그 시험이 이미 있다(`af:crates/af-host/src/agy_acp.rs:33-46`, `:83-113`) |
| T3 | agy를 모델 프록시로 쓰지 않는다 (b) | agy 턴의 응답 글로 위임이나 다음 봇을 정하지 않는다. 결정은 MCP 도구 호출로만 받는다(ADR-0011). 한 번 묻고 글만 받는 호출은 agy에 없다(`text_only_one_shot: false`). 예외는 화면에 보일 짧은 글 하나다(§2.7). Desk의 HTTP API와 `/mcp`는 agy를 "프롬프트를 넣으면 글이 나오는 모델"로 밖에 내주지 않는다. af는 핵심 도구를 끄지 않고 `--json-schema`를 쓰지 않는다(정본 `:671`) | `tests/provider_conformance.rs`에 줄을 더한다 `[제안]`: agy의 `text_only_one_shot`이 거짓이고, agy 응답에 태그가 있어도 위임과 전달이 일어나지 않는다. 새 규칙 `agy-no-text-driven-loop` `[제안]`: `parse_subagent_plan`, `parse_room_response`를 부르는 곳이 agy 분기에 닿으면 실패 |
| T4 | 한 사람의 구독을 여러 사람에게 내주지 않고, 동종 프로바이더 구독 계정 자동 전환·순환을 기본 전면 금지하되 2026-12-27 소유자 승인 `B9-optin` 경계만 예외로 둔다 (c) | (1) 구독 봇의 채널 바인딩은 소유자 전용(§1.2). (2) 실행 시점에도 본다 `[결정 5]`: 턴을 시작한 쪽이 소유자가 아니면 구독 로그인 계정으로 풀리지 않고 `subscription_owner_only_required`로 끝난다. 대상은 채널로 들어온 다른 사람의 메시지와 소유자 승인이 없는 외부 이벤트다. (3) 원격과 모바일: LAN 비밀번호 방식은 꺼져 있고, 헤드리스 호스트의 진입은 소유자가 짝지은 기기 세션뿐이다(계약 §7.6). 모바일은 허용 프로젝트 범위의 계정·사용량 조회와 명시 허용 대화 수동 선택만 허용하며 호스트 로그인·계정 변경·개별 로그아웃·CLI 갱신은 서버에서 차단한다. 초대나 팀 공유 기능을 구독 프로바이더에 잇지 않는다. (4) **`#1982` 기본 전면 금지 유지 + 2026-12-27 소유자 승인 옵션 A(`B9-optin`) 개정:** 기본값은 여전히 자동 전환 전면 금지(구형 전역 `settings.providers.autoSwitchOnLimit`·프로바이더별 `settings.providers.accountFailover.<provider>.autoSwitchOnLimit`·`switch-account`의 `autoSwitchOnLimit: true`/`accountId` 생략/비어 있지 않은 `backupAccountIds` 모두 실효 `false` 및 `409 account_auto_switch_forbidden` 유지). 오직 설치 소유자가 신규 명시 필드 `settings.providers.accountFailover.<provider>.ownerAutoRotate = true`(데이터 기반 임의 정규 제공자 키 지원, 기본 `false`, `AFDESK_B_OFF=1` 시 즉시 비활성)를 직접 켠 경우에만 Class B `B9-optin` 경계 아래 같은 프로바이더의 격리·신원 검증 완료(`officialLogin && identityVerification && isolatedMultiProfile`) 구독 계정 간 N-계정 자동 순환(선택적 `proactiveSwitchRemainingPct: 1..=50`, `backupAccountIds` 비어 있으면 불변 ID 라운드 로빈 커서, `2 → 1` 우아한 폴백, `N → 0` `earliestResetsAt` 정직 중단)을 허용한다. 이때도 소유자 전용 시작(`initiator == Owner`), 교차 제공자 점프 `0`건, API 과금 무음 대체 `0`건, 부작용 0건 턴 내 재시도 가드(부작용 후 `#2738 reseed`), 클라이언트 전역 차단 서킷 브레이커(연쇄 전환 `0`건), `AccountFailureClass::BillingInactive` + 2회 연속 관측 소프트 강등 확인, T1/T2/T3/T5/T6 불변식은 Class A로 영구 보존한다. 설정 저장·검증과 사용량 정책은 Rust 서버(`af-desk-db`, `af-desk-server`)가 단일 진실 공급원으로 집행한다(클라이언트 이중 코어 금지). (5) af: agy 실행은 호출한 사람의 로그인만 쓰고 주체가 `ci`면 거절한다(정본의 규범 줄을 코드 검사로). **예외(2026-12-22 소유자 결정, 아직 닫힘):** 소유자의 컴퓨터에서, 소유자가 자동 실행을 켠 프로젝트의, 신뢰 규칙을 통과한 이슈만 공장이 시작할 수 있다(`CONTRACTS.md` §53.8). 무인 사용에 대한 약관을 확인하고 결과를 §2.5에 적기 전에는 열지 않는다 | DB 시험(이미 있음). 실행 시점 시험 `[결정 5]`: 소유자가 아닌 발신자의 채널 메시지가 agy 구독 봇을 깨우지 못한다. 사용량 원장에 시작한 쪽의 종류를 적고, "agy 구독 행 가운데 소유자가 아닌 것 0건"을 시험으로 고정한다. 구독 자동 전환 차단·옵트인 시험(세션·봇·룸·워크플로·재시도 공통, `#1982`·`#1983`·`B9-optin`): (a) 기본값·구형 `autoSwitchOnLimit: true` 설정·복원본·`AFDESK_B_OFF=1`·비소유자 시작 모두에서 자동 전환 `0`건(가드 제거 시 즉시 실패), (b) 구형 클라이언트의 `switch-account` `autoSwitchOnLimit: true`·`accountId` 생략·`backupAccountIds` 요청 `409 account_auto_switch_forbidden`, (c) `ownerAutoRotate: true` + 소유자 + 격리 검증 완료 조합에서만 같은 프로바이더 순환 허용(교차 제공자·부작용 후 재시도·클라이언트 차단 연쇄·`billing_inactive`/미검증 대상 `0`건), (d) 3종 형식 모델(`failover_model`, `session_failover_model`, `policy_model`) 반례 `0`건 |
| T5 | 자동 호출을 묶는다 | `agy usage`는 수동과 `300`초 캐시 하한(§7.1; 계약 §26.7 사용량 단일 정책의 기본 `60`초보다 긴 제공자 하한 우선)을 유지한다. 모델 목록은 수동. 세션 내부 CLI 자체 자동 갱신은 상수로 끄고(`AGY_CLI_DISABLE_AUTO_UPDATE=true`), 호스트 CLI 갱신은 계약 §32의 소유자 명시 수동·선택형(기본 OFF, 배포 후 24시간 유휴) 경계만 따른다 | 프로브가 캐시 수명 안에서 한 번만 실행된다는 시험(가짜 `agy`의 호출 횟수 파일) 및 세션 환경 변수 검증 |
| T6 | 정체를 속이지 않는다 | `clientInfo`는 `agentflow-desk`(`agy_acp.rs:51-53`), af는 `agentflow` | 상수 시험. `--override_user_agent_name` 금지(T2) |

T1에서 로그인 폴더는 위치만 확인한다(`#2588`, 2026-12-23 소유자 결정). 내용 읽기, 복사, 옮기기는 계속 금지한다. 로그인 폴더, 로그인 파일이나 그 윗폴더가 링크면 `LoginGuard`(`server-rs/crates/af-desk-server/src/policy_shadow.rs`)가 실제 위치를 찾아 그곳에도 쓰지 못하게 한다. 프로바이더 이름으로 나누지 않고 등록부의 `login_store`에 적힌 경로와 그 프로바이더의 프로필 환경 변수가 가리키는 경로에 모두 같은 규칙을 쓴다.

예외가 하나 있다. 링크가 가리키는 폴더가 홈이나 다른 기본 설정 폴더(`.claude`, `.codex`, `.gemini/antigravity-cli`)의 실제 위치를 품으면 그 폴더 전체는 막지 않는다. 막으면 그 안의 설정 저장과 보통 작업까지 막히기 때문이다. 이때도 링크의 이름으로 쓰는 것과 `login_store`에 적힌 로그인 파일의 실제 위치에 쓰는 것은 막는다. 프로필 환경 변수로 정한 폴더는 파일을 하나씩 따라가지 않으므로 링크의 이름으로만 막는다.

`agy-no-credential-io`는 `login_store`나 `login_store_names`를 쓰는 함수가 파일을 읽거나 복사하거나 옮기거나 열면 실패한다. 그 함수가 경로나 글자(`PathBuf`, `String`, `Vec<String>` 등)를 돌려주고 같은 파일의 다른 함수가 열어도 실패한다. 이 규칙은 파일 하나 안에서 이름을 따라가므로 아래 여섯 가지는 막지 못한다. 리뷰에서 확인한다.

1. 경로를 인자로 받는 다른 함수가 파일을 연다.
2. 다른 파일의 함수가 돌려준 경로를 연다.
3. `LoginStoreSpec` 값을 인자로 받아 `home_dirs`나 `files`의 경로를 연다.
4. 경로를 다른 이름의 필드에 담고, 다른 함수가 그 필드의 경로를 연다.
5. 함수가 경로를 `impl Iterator`나 `Box<dyn Iterator>`로 돌려주고, 다른 함수가 꺼내서 연다.
6. 구조 분해하면서 `login_store: spec`처럼 이름을 바꾸고, 바꾼 이름으로 연다.

T2에서 본인 캘린더의 빈 시간 조회(#2005)는 `server-rs/crates/af-desk-server/src/personal_connections/calendar.rs`에만 `https://www.googleapis.com/auth/calendar.freebusy`와 `https://www.googleapis.com/calendar/v3/freeBusy`를 정확히 허용한다. 다른 모듈, agy 함수, 경로·쿼리 추가와 대소문자 변경은 거절한다. 공유 달력 조회, 일정 생성과 초대는 허용하지 않는다.

T2에서 개인 계정 연결은 별도로 검사한다(#2001). `server-rs/crates/af-desk-server/src/routes_batch3/personal_oauth.rs`에서만 계정 확인용 `https://openidconnect.googleapis.com/v1/userinfo`와 권한 취소용 `https://oauth2.googleapis.com/revoke`를 정확히 일치할 때 허용한다. 경로 추가, 쿼리 추가, 대소문자 변경은 거절한다. agy 모듈 안에서는 두 주소를 모두 차단한다. 기존 메일 읽기 범위와 토큰 교환 주소는 `connectors_runtime.rs`의 상수를 재사용한다.

T2의 `TurnTransport::AcpSession` 구성은 `providers/agy.rs`와 `providers/grok.rs`에만 허용한다(#4946). Grok 대화도 ACP를 쓰기 때문이다. agy 실행 파일을 띄우는 곳과 하위 명령의 제한은 바꾸지 않는다. `providers/grok.rs`에서 agy를 띄우면 그대로 실패한다.

### 2.5 무인 사용 약관 확인 기록 (전제 조건, 미확인)

T4 (5)의 예외를 여는 전제다. **아직 확인하지 않았다.** 아래가 모두 채워지고 판단이 "허용"일 때만 연다. "금지"나 "분명하지 않음"이면 닫아 두고 소유자에게 묻는다. §1의 2026-12-05 조회는 헤드리스 모드를 허용한다고 적었지만, 사람이 없는 자동 시작을 다뤘는지는 적지 않았다.

| 확인한 날짜 | 문서 주소와 개정일 | 해당 문구 | 판단 | 확인한 사람 |
|---|---|---|---|---|
| `[미확인]` | `[미확인]` | `[미확인]` | `[미확인]` | `[미확인]` |

### 2.6 전 제공자×N · 향후 제공자/모델 동일 능력 표 및 AGY 단계별 개방 원칙 (D20 S0)

- **하드코딩된 2계정 상한 금지 (`ADR-0013 §2.8`).** `claude`, `codex`, `agy`를 포함한 모든 현행 제공자와 향후 추가되는 모든 제공자·모델은 동일한 8필드 `ProviderAccountCapabilities`(`af-protocol::ProviderAccountCapabilities`, `CONTRACTS.md` §26.7) 능력 표 기반 N-계정(`×N`) 격리·로그인·전환 계약을 따른다. `×2` 고정 상한과 제공자 이름 분기를 계약·서버·클라이언트 어디에도 두지 않는다.
- **증거 기반 개방과 fail-closed 기본값.** 8개 능력 필드의 기본값은 모두 `false`다. `officialLogin && identityVerification && isolatedMultiProfile`이 모두 실측으로 입증된 제공자(현행·향후 동일)만 N개 계정을 개방하며, 미검증 능력은 `false`로 닫는다.
- **AGY 단계별 개방 순서(상한 없는 능력 게이트) 및 `agy 1.6.4` 실측 기록:**
  1. **단일 공식 ACP 로그인:** 기존 T2 허용 범위(`agy acp`, `agy acp --login`)의 공식 브라우저·터미널 인증을 먼저 제공한다. `agy login` 하위 명령은 T2 허용 목록 밖이므로 이 개정으로 열지 않는다.
  2. **수동·옵트인 N-계정 격리 실측 전제:** 2026-12-27 `agy 1.6.4` 라이브 프로브에서 격리 `HOME` 설정 시 독립 `.gemini/antigravity-cli` 디렉터리가 생성됨을 확인했으나, 실제 2개 계정 동시/교차 로그인 격리(`isolatedMultiProfile` + `identityVerification`)는 아직 `[미확인]`이다. 따라서 실측 2-계정 로그인 격리 증거가 확보되기 전까지 `agy`의 해당 능력 필드는 `false`(fail-closed)로 유지한다.
  3. **개별 로그아웃 · 동시 실행 · 계정별 사용량:** `individualLogout`, `concurrentMultiAccount`, `perAccountUsageSource`는 각각 독립 증거를 확보한 뒤 개별적으로 연다.
- **전 제공자 공통 기본 금지 및 `B9-optin` 경계 유지.** 구형 자동 전환, 무음 대체, 다른 계정 원문 전달, 토큰 중계는 현행·향후 모든 제공자와 모델에서 영구 금지한다(`409 account_auto_switch_forbidden`, `409 account_switch_retry_transfer_forbidden`, `409 account_switch_new_session_required`). 동종 프로바이더 N-계정 자동 순환은 §2.4 T4와 §4의 `B9-optin` 경계(소유자 명시 `ownerAutoRotate: true`, `AFDESK_B_OFF=1` 비활성, 격리·신원 검증 완료 프로필, 부작용 0건 가드)에서만 예외적으로 허용한다. 원클릭 공식 CLI 로그인 세션 계약(`POST /api/provider-accounts/:id/login-command`의 `{}`·`start`·`status`·`cancel`)과 공용 합성 fixture는 `CONTRACTS.md` §26.7, `server-rs/crates/af-protocol/src/provider_login.rs`, `design/fixtures/provider-login/v1/`를 정본으로 삼는다.

### 2.7 화면에 보일 짧은 글 예외 (소유자 결정 2027-01-01, `#4943`)

T3의 범위를 좁힌다. agy에게 한 번 묻고 글만 받는 호출을 **화면에 보일 짧은 글**에만 허용한다. 대상은 대화 제목, 알림 요약, 개인 초안 셋이다. 아래 조건은 모두 Class A다.

1. 그 글로 다음 실행, 위임, 봇을 정하지 않는다. 다음 턴의 지시문에도 넣지 않는다. 대화 제목은 인수인계·리뷰 지시문과 대화의 `purpose`에 넣지 않고, 지시문은 사용자의 첫 요청 첫 줄로 대화를 가리킨다. PR 알림 요약은 알림 본문에만 쓰고 수정 턴의 지시문에는 넣지 않는다. 소유자가 누르는 초안 말투 다듬기는 같은 초안을 한 번 더 고치는 일이라 개인 초안에 든다.
2. HTTP API와 `/mcp`로 밖에 내주지 않는다.
3. 소유자가 시작한 일에서만 부른다. 다른 제공자를 부르던 자리에서만 부르고 호출 횟수를 늘리지 않는다.
4. 수정하지 않은 `agy acp`를 빈 임시 폴더에서 부른다. 프로젝트 폴더, MCP, 스킬을 붙이지 않는다. 승인 요청은 거절한다. 도구 호출이나 승인 요청이 보이면 그 턴을 멈추고 실패로 끝낸다(`display_text_tool_requested`).
5. 읽기 전용 격리(`providers.agyReadOnlySandbox`, `CONTRACTS.md` §30.2)를 그대로 거친다. 꺼져 있거나 이 컴퓨터가 지원하지 않으면 부르지 않고 기본 제목을 쓴다. 이때 모델 목록의 `oneShot`은 `false`이고 `utilityModel` 저장은 `capability_unavailable`로 거절한다.
6. 대화 기록은 그 호출의 임시 폴더에만 두고(`--gemini-dir`) 끝나면 그 폴더만 지운다. 계정을 따로 지정한 호출은 그 계정의 폴더를 쓴다. 로그인 파일은 읽거나 복사하지 않는다.

능력은 `display_only_text` 한 칸으로 표시한다. 후속 제안, 인수인계 요약, QA 요약은 이 예외에 들지 않는다.

## 3. 대안 및 영향 비교

아래 표는 설계 근거 문서 §3의 표(안 A, B, C, D)에서 옮겼다. 표 안의 절 번호와 표시는 그 문서의 것이다.

| 안 | 닿는 범위 | 장점 | 단점 | 요구 충족 |
|---|---|---|---|---|
| **A. 지금대로** (Desk는 `agy acp`, af는 `claude`, `codex`만) | 없음 | 코드와 계약 변경 0. 관측된 세 사례와 같은 경로 `[인계]` | agy가 af 코딩과 af 리뷰를 맡지 못한다 | **못 한다** |
| **B. 전부 `agy -p`로** | `agy_acp.rs`(7,362줄), `providers/agy.rs`, `agy_routing.rs`, ADR-0011, ADR-0024 | 실행기가 단순해진다. `--settings`로 세션 한정 설정을 줄 수 있다 | 권한 요청에 답할 길이 없어 ADR-0024의 방어 (2)와 (3)이 사라진다(`agy_acp.rs:994-1033`, `:2741-2813`가 기대는 왕복이 `-p`에는 없다). 도구가 거절돼도 종료 코드 0으로 끝날 수 있다(`native-cli-mobile-evidence.md` A3, 2026-11-22 문서 근거). af 코어의 결정(정본 `:408`)과 어긋난다. 채택 사례 0 `[인계]` | 코딩은 되지만 안전 장치를 잃는다 |
| **C. 섞어 쓰기** (세션과 봇은 `acp`, 리뷰어와 하위 에이전트는 `-p`) | C-1: `REVIEW.md`, `providers/agy.rs`. C-2: af 코어 리뷰 경로와 계약 | Desk 기능을 잃지 않는다. 리뷰어 실행기가 `claude`, `codex`의 `-p` 실행기와 모양이 같다 | 같은 실행 파일에 경로가 둘이다. af 코어에는 ACP 런처가 이미 있어 `-p` 리뷰어 실행기는 두 번째 구현이 된다. `-p`의 읽기 전용은 `--mode plan`, `--sandbox`, `--settings`의 조합에 기대는데 셋의 병합 동작이 `[미확인]`이고 실패가 조용하다. 코딩 워커는 여전히 없다 | 리뷰만 채운다 |
| **D. ACP 한 경로, 실행 주체는 둘 (확정)** | Desk: `providers/agy.rs` 두 필드, 프로브, 검사 규칙. af: 배선, 상수 전환, 리뷰어 프로필, pin. 계약: ADR-0002 C-2와 `CONTRACTS.md` 네 절 | 요구를 전부 채운다. 방어 장치(권한 왕복, OS 샌드박스, 그룹 정지)가 워커와 리뷰어에 같은 코드로 걸린다. af 코어에 병합된 런처와 가짜 상대 시험을 그대로 쓴다. Desk에 두 번째 코딩 실행기를 만들지 않는다 | 사람 측정이 선행 조건이다(M-11, M-12, M-13, R-1~R-6). 계약 개정이 두 저장소에 걸친다. macOS의 관리형 워커는 agy가 처음이라 화면의 진행 표시를 새로 확인해야 한다 `[미확인]` | **충족** |

## 4. Class A/B 경계 및 Unship 조건

아래 두 표(Class A 6행, Class B의 B1~B8과 Unship 트리거)는 설계 근거 문서 §9에서 옮겼으며, 2026-12-06 개정(`s26-7-amendment` 안 1)으로 더했던 Class B `B9` 자동 백업 순환 하네스는 2026-12-20 `#1982` 개정으로 트리거 (3)(약관·정책 차단)을 발동해 폐기(Unship)한다. 표 안의 절 번호는 그 문서의 것이다.

**Class A (영구).** 모델이나 CLI가 좋아져도 그대로 둔다.

| 대상 | 위치 |
|---|---|
| ADR-0024의 권한 해석, 3중 방어, 작업 폴더 격리, 단일 쓰기 잠금 | `providers/agy.rs:115-128`, `agy_acp.rs:945-1057`, `:2741-2813` (ADR-0024 §4가 이미 A로 분류) |
| 닫힌 argv와 환경 목록, 정직한 `clientInfo` (T1, T2, T6) | `agy_acp.rs:36-53`, 새 검사 규칙 |
| 응답 글로 실행을 정하지 않는 규칙 (T3) | ADR-0011, `agy_routing.rs` |
| 구독 프로바이더의 소유자 전용 실행, 구독 계정 자동 전환·순환 전면 차단(구형 opt-in 설정 무효화 포함), 신원·격리 검증, 기기 권한 차단, CLI 자격 증명 파일 비접근 (T4, T1) | `server-rs/crates/af-desk-db/src/write_bots.rs`, `server-rs/crates/af-desk-db-base/src/settings.rs`, `server-rs/crates/af-desk-server/src/session_runner.rs`, `server-rs/crates/af-desk-server/src/bot_chat_runner.rs`, `server-rs/crates/af-desk-server/src/account_failover.rs`의 자동 전환 차단 가드(`#1983`에서 B9 자동 순환 경로 제거 후 차단 가드만 유지) |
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
| B10 | 화면에 보일 짧은 글을 만드는 agy 호출 (§2.7, `providers/display_text.rs`) | 기본 제목과 원문 알림으로 돌아간다 | agy가 대화 제목을 스스로 알려 주면 지운다 |
| B11 | 사람이 승인을 거절한 뒤 `agy`가 글 없이 보낸 `end_turn`을 거절로 적는 보완 (`agy_acp.rs`의 `TurnReply::DeniedByUser`, `#5111`) | `empty_cli_response` 실패로 돌아간다. 성공으로 바뀌지 않는다(닫는 쪽) | `agy` CLI가 거절 뒤 구조화된 거절 종료 사유나 자체 안내 글을 일관되게 주면 지운다 |
| B9 | **[2026-12-20 `#1982` Unship / 폐기 확정]** 구 `s26-7-amendment`의 프로바이더별 복수 구독 계정 자동 백업 순환·한도 모달 사전 선택/"다음에 묻지 않기"·자동 전환 설정 UI 하네스(`account_failover.rs` 자동 순환 경로, GPUI·Web·모바일의 자동 전환 진입점) | 자동 백업 순환은 `AFDESK_B_OFF` 여부와 무관하게 Class A로 영구 차단한다(실효 `false`, 자동 전환 `0`건). 공식 출처 기반 계정별 사용량·초기화 시각 표시와 수동 계정 선택 UI만 계약 §26.7 경계 아래 유지한다 | **트리거 (3) 약관·정책 차단 발동 (`#1981`, `#1982`):** 공급자 약관의 한도 우회 금지 원칙에 따라 구독 계정 자동 순환 하네스를 `#1983`(서버)과 `#1989`(UI)에서 제거하고 구형 설정을 실효 `false`로 영구 무효화한다(이력 보존 목적상 행 번호 B9만 남긴다). |
| B9-optin | **[2026-12-27 소유자 승인 옵션 A]** 소유자 명시 옵트인 N-계정 구독 자동 순환 하네스(`settings.providers.accountFailover.<provider>.ownerAutoRotate`, 기본 OFF, `proactiveSwitchRemainingPct: 1..=50 \| null`, `backupAccountIds` 우선순위 및 불변 ID 라운드 로빈 커서, `2 → 1` 우아한 폴백, `BillingDowngradeTracker`, `account_failover.rs` 순수 선택 엔진) | `ownerAutoRotate == false`(기본값) 또는 `AFDESK_B_OFF=1`이면 자동 전환 `0`건(`ClassBDisabled`/`OptInDisabled`)으로 즉시 닫히고, `409 account_unavailable` 및 `#1982` 구형 설정 무효화가 그대로 동작한다. T1/T2/T3/T5/T6과 소유자 전용·부작용 0건·클라이언트 차단 서킷 브레이커는 Class A로 유지된다 | (1) 지원 제공자가 공식 다중 구독 풀링/라우팅을 기본 제공해 로컬 순환 하네스가 불필요해질 때, (2) 공급자 약관·정책 변경으로 명시적 소유자 옵트인 순환이 금지될 때, (3) 30일 정기 점검(`ADR-0023`)에서 실효 이득 없음이 확인되고 적합성 통과 + 사람 승인이 갖춰질 때 `B9-optin` 경계만 제거한다. |
