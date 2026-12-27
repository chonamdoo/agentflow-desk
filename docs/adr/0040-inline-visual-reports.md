# ADR-0040: 인라인 시각 보고서 — `render_report` MCP와 고정 A2UI Express 템플릿(B안) 채택

- **상태**: 채택 (Accepted). D17 S0 계약·ADR·공용 fixture 확정.
- **날짜**: 2026-12-26
- **기준 커밋**: `dfe76c5ad3` (`origin/main` 대조)
- **적용 범위**: `design/SPEC/CONTRACTS.md`(§7.4·§7.6·§26.1·§26.8·§28·§37 제9~10항; `#3226`으로 구 제5~6항에서 번호 이동), `docs/design/nara/PARTS.md`, `design/fixtures/inline-reports/v1/`, 후속 병렬 구현(서버 S1–S4, Mac M1–M2, Web W1–W3, Android A1–A2, iOS I1–I2)
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0029`](0029-end-to-end-wiring-gates.md)

**결정 한 줄:** 대화 안의 KPI·비교 막대·진행률·표 보고서는 B안(`render_report` MCP → Rust 검증·비율 계산 → 고정 A2UI Express 템플릿 → `assistant_message.genuiBlocks` `presentation: "report.v1"`)으로 구현한다. 자유 HTML(A안)과 하이브리드(C안)는 채택하지 않는다.

---

## 1. 배경 및 현재 확인 사실

사용자가 진행률·성능 비교·통계·중간보고를 물으면 에이전트가 글 대신 4개 앱(Web·Mac GPUI·Android·iOS)에서 같은 수치로 보이는 읽기 전용 보고서를 제공해야 한다. 현재 저장소에서 확인한 기준 사실은 아래와 같다.

| 확인한 사실 | 근거 |
|---|---|
| `CONTRACTS.md` §37은 모델 출력과 서버 고정 템플릿 모두 공식 A2UI Express 원본을 쓰도록 규정한다 | `design/SPEC/CONTRACTS.md` §37 |
| 코어 카탈로그는 공통 컴포넌트 17종, 기본 종류 6종, `catalogId: "agentflow.a2ui.v1"`, `version: "1.0"`이다 | `server-rs/crates/af-protocol/src/a2ui_express.rs:7-63` |
| 권한 화면·상태 배지·비용 계량·게이트 결과를 흉내 내는 컴포넌트와 금지 문구 목록이 이미 있다 | `server-rs/crates/af-protocol/src/a2ui_express.rs:141-199` |
| 금지 승인 문구 검사기는 평범한 `"확인"` 단어도 포함한다 | `server-rs/crates/af-protocol/src/a2ui_express.rs:168-181` |
| 고정 표 템플릿(`compile_table_a2ui_express`)과 진행률 템플릿(`compile_progress_group_a2ui_express`)이 이미 존재한다 | `server-rs/crates/af-protocol/src/a2ui_templates.rs:814`, `server-rs/crates/af-protocol/src/a2ui_templates.rs:1034` |
| Express 컴파일러(`compile_express_source_surface`)와 세션 인라인 블록 빌더(`build_session_genui_blocks`)가 존재한다 | `server-rs/crates/af-desk-server/src/session_genui.rs:602`, `server-rs/crates/af-desk-server/src/session_genui.rs:817` |
| DB 저장 시 `stamp_genui_block_ids`가 `{item_id}:{fence_index}`로 `blockId`·`surfaceId`를 찍고 `agent.item.completed` 이벤트를 발행한다 | `server-rs/crates/af-desk-db/src/write_sessions.rs:460`, `server-rs/crates/af-desk-db/src/write_sessions.rs:4492`, `server-rs/crates/af-desk-db/src/write_sessions.rs:4531` |
| 메시지당 GenUI 블록 상한은 8개·총 256 KiB다 | `server-rs/crates/af-desk-server/src/decision_grounding_scalars.rs:9-10` |
| 봇 GenUI 제출 경로는 `bot_approvals`에 승인 요청을 기록하고 `approvalId`를 돌려주므로 읽기 전용 보고서에 재사용할 수 없다 | `server-rs/crates/af-desk-server/src/routes_batch3/bot_genui_skills.rs:507`, `server-rs/crates/af-desk-db-bots/src/bot_genui.rs:406` |
| 로컬 MCP HTTP 처리기(`handle_mcp_request`)가 단일 루프백 `Host`, `Origin` 거절, bearer 토큰 인증을 강제한다 | `server-rs/crates/af-desk-server/src/mcp_http.rs:200`, `server-rs/crates/af-desk-server/src/mcp_http.rs:248` |
| 공통 MCP 응답 봉투(`envelope_output_schema`, `ok_envelope`, `err_envelope`)가 이미 존재한다 | `server-rs/crates/af-desk-server/src/mcp_contract.rs:109-145` |
| 일반 세션의 `TurnRequest`는 `routing: None`이며 `TurnRequest`에는 아직 보고서 MCP 첨부 필드가 없다 | `server-rs/crates/af-desk-server/src/session_runner.rs:9269`, `server-rs/crates/af-desk-server/src/providers/mod.rs:2643-2662` |
| 일상 대화는 기본적으로 자동 스킬 선택이 비활성화되어 있다 | `server-rs/crates/af-desk-server/src/session_runner.rs:3323-3335` |
| 승인·머지·보내기 확인은 앱만 그리며 AI가 조합할 수 없다 | `docs/design/nara/PARTS.md:168` |
| 코딩 실행 완료의 유일한 진실은 `run.done`이다 | `design/SPEC/CONTRACTS.md` §26.1 |

## 2. 대안 비교

| 대안 | 영향 범위 | 장점 | 단점·위험 | 판정 |
|---|---|---|---|---|
| **A. 자유 샌드박스 HTML** | 서버 브라우저 격리기, Web iframe, Mac 웹 영역, Android WebView, iOS WKWebView | 자유로운 대시보드와 즉석 차트를 만들 수 있다 | CSS만으로 승인·성공 배지를 흉내 낼 수 있어 화면 위조 방지가 어렵다. 4앱 모두 별도 실행 환경·보안·접근성·오프라인 재생 비용이 생긴다 | 기각(독립 문서 보기 요구가 생기면 재검토) |
| **B. 네이티브 구조화 카드 + 고정 A2UI Express 템플릿 (채택)** | `af-protocol`, `af-desk-server` 턴 MCP·저장, `capabilities`, 4앱 기본 보고서 부품 | 4앱이 같은 데이터·`barBps`·부품을 써서 결과가 일치한다. HTML·JS 실행 경로가 0건이다. 기존 `genuiBlocks`, 표 분류기, `NaraNum`을 재사용한다 | 초기 표현은 4종(KPI·비교 막대·진행률·표)으로 제한된다. 자유로운 맞춤 그래픽은 후속 확장 대상이다 | **채택** |
| **C. 하이브리드(HTML + 구조화 JSON)** | A안과 B안 경로 모두 | 웹에서 자유도와 기본 호환을 함께 얻으려 한다 | 두 보안 검증기와 두 표현 경로를 영구 유지해야 한다. 웹과 모바일 결과가 갈라지고 수치 불일치·재생 정책 부담이 가장 크다 | 기각 |
| **D. 모델이 Express `<a2ui>` 직접 작성** | 기존 컴파일러·스킬 | 새 MCP 도구 없이 기존 경로만 쓴다 | 모델이 데이터와 화면 구조를 함께 써야 해 오류가 늘고, 비교 막대와 진행률의 의미를 구분하기 어렵다 | 보조(B안 내부 컴파일 경로로 재사용) |

## 3. 결정

1. **단일 MCP 도구(`afdesk_report` / `render_report`).** `version: 1`, `afdesk.inline-report/1`, `local_write(true)`로 정의한다. 사용자가 직접 시작한 일반·프로젝트 세션 중 도구 사용이 허용된 턴에만 루프백 MCP로 연결한다(`NoTools`, `UnattendedReject`, `AfWorker`, 자동화 턴 제외).
2. **턴 수명 분리.** `render_report`는 검증·컴파일 뒤 열린 턴의 임시 저장소에만 보관하고(`state: "staged"`), 턴이 성공할 때 `assistant_message`와 함께 저장한다. 취소·실패·계정 전환·재시도 시 임시 보고서를 폐기한다.
3. **고정 와이어 형식과 `barBps`.** 새 최상위 `kind`나 새 컴포넌트를 만들지 않는다. `block.kind: "table"`과 고정 A2UI Express 표 템플릿(`Card`, `Column`, `Row`, `Text`, `Divider`)으로 컴파일하고, 서버가 `presentation: "report.v1"`과 `a2ui.dataModel.report`(`role`, `unit`, `barBps`, `source`, `asOf`)를 채운다. `barBps`는 0~10000 정수로 서버가 계산하며 `current < total`일 때 반올림으로 조기 `100%`를 만들지 않는다.
4. **의미 분리.** 비교 막대의 `10000`과 진행률의 `100%`는 완료 배지·병합 가능 상태·성공 색상을 자동으로 켜지 않는다. 보고서 수치는 `run.done`·`af` 원장·결정 카드 근거 검증·`bot_approvals`와 완전히 독립된다.
5. **표시 위치와 대체.** `report.v1`은 답변 본문 **위**에 표시하고, 호출 1회의 1~4개 블록을 한 묶음으로 그린다. MVP에서는 한 답변에 결정 카드와 섞지 않는다. 모르는 `presentation`이나 `role`은 `block.kind: "table"` 일반 표와 본문으로 안전하게 대체한다. 본문이 비면 서버가 짧은 대체 문장을 만들어 모바일의 빈 메시지 폐기를 막는다.
6. **기능 표지.** `sessions.inline_reports`를 등록하되(`capabilities.schema == 1`), 같은 실제 서버로 4앱 통합 검증을 통과하기 전까지 기본값은 `disabled`로 둔다.
7. **검사 구분.** `authority_mimicry`는 제목·권한 표시·동작 모방과 일반 데이터 셀 문구를 구분해 `"확인"` 같은 평범한 데이터 단어로 정상 보고서를 막지 않는다.

상세 스키마·상한·오류 코드 12종·검증 우선순위·보안 불변식은 [`design/SPEC/CONTRACTS.md`](../../design/SPEC/CONTRACTS.md) §37 제9~10항이 정본이다. 화면 규칙은 [`docs/design/nara/PARTS.md`](../design/nara/PARTS.md), 공용 검증 데이터는 [`design/fixtures/inline-reports/v1/README.md`](../../design/fixtures/inline-reports/v1/README.md)에 둔다.

## 4. Class A / Class B 경계와 Unship 조건

[`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md) §2.3에 따라 영구 코어(Class A)와 삭제 가능 보완(Class B)을 나눈다.

| 부류 | 대상 | 격리 및 끄는 방법 |
|---|---|---|
| **Class A (영구 유지)** | 구조화 데이터 계약, 수치·크기·필드 검증, 권한 위조·비밀정보 차단, Express 컴파일·카탈로그 검증, 저장·재생·식별자(`blockId`/`surfaceId`), 4앱 기본 보고서 UI | 상시 유지. `AFDESK_B_OFF=1`이나 표지 비활성 상태에서도 이미 저장된 `report.v1` 기록은 검증·표시한다 |
| **Class B (삭제 가능)** | 자율 호출을 유도하는 도구 설명·짧은 턴 지침, 호출 예시·선택 스킬, 프로바이더별 MCP 연결 보완, 호출 실패 시 수정 유도, 선택적 호출 의도 탐지, 모델별 임시 호환 처리 | `AFDESK_B_OFF=1` 및 `sessions.inline_reports` 표지로 즉시 끌 수 있다 |

**Unship 조건:** 프로바이더가 같은 구조화 보고서 데이터 계약을 별도 유도 문구·MCP 연결 보완 없이 기본 출력으로 안정적으로 생성하고, 4개 앱의 공용 fixture 9종 회귀 시험을 모두 통과하면 Class B 항목을 단일 diff로 제거한다.

## 5. 후속 병렬 작업 분할

S0(이 ADR·계약·`PARTS.md`·공용 fixture) 확정 후 아래 순서로 파일 중복 없이 진행한다.

- **서버·Mac 트랙**: S1(`af-protocol` 스키마·컴파일) → S2(`inline_report_mcp.rs`·어댑터) · S4(`capabilities`·생성 타입) → S3(`session_runner`·저장 통합), 병행 M1 → M2(Mac GPUI).
- **Web·모바일 트랙**: W1 → W2 → W3(Web), A1 → A2(Android), I1 → I2(iOS).
- **게이트**: 4개 앱을 같은 실제 서버에 연결해 통합 검증을 통과한 뒤에만 `sessions.inline_reports`를 연다.

## 6. 미확인 사항

- `[미확인]` 프로바이더별 실제 자율 호출률과 모델 간 편차(목표: 보고 질문 90% 이상, 일반 대화 불필요 호출 5% 이하 — 소유자 승인 실측 전).
- `[미확인]` 최대 크기(6열×12행, 한글 96자 셀 등)에서 기존 Express 컴파일 예산 통과 여부(S1 단위 시험에서 실측).
- `[미확인]` 4개 앱 실제 화면 렌더링·접근성·성능(M2·W3·A2·I2 및 동일 실제 서버 검증에서 실측).
