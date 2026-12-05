# ADR-0027: agy 1급 프로바이더 편입과 약관 경계

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05
- **적용 범위**: `server-rs` (`af-desk-server`, `af-desk-db`), GPUI·Web의 시작 창과 리뷰 패널, `af` 코어와의 계약(`CONTRACTS.md` §3.4, §14, §18.1, §26.2, §26.6, §26.7)
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0011`](0011-agy-routing-through-per-turn-desk-mcp-tools.md), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0024`](0024-scoped-bot-workspace-write.md)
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

설계 근거 문서 §8의 T1~T6을 그대로 옮긴다. 구독 로그인 프로바이더의 소유자 전용 실행과 계정 자동 전환 금지는 `CONTRACTS.md` §26.7이 정본이다.

## 3. 대안 및 영향 비교

설계 근거 문서 §3의 표(안 A, B, C, D)를 그대로 옮긴다.

## 4. Class A/B 경계 및 Unship 조건

설계 근거 문서 §9의 두 표(Class A 6행, Class B의 B1~B8과 Unship 트리거)를 그대로 옮긴다.
