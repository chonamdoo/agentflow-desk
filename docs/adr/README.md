# ADR 색인

이 폴더의 아키텍처 결정 기록(ADR) 목록이다. 상태는 각 파일 머리말 값을 옮겼다(2026-12-06 기준). 머리말 형식은 둘이다. 0001–0020은 YAML `status:`, 0021–0029는 `- **상태**:` 목록이다. 형식은 통일하지 않았다.

| 번호 | 제목 | 상태 | 한 줄 요약 | 대체 관계 |
|---|---|---|---|---|
| [0001](0001-coding-and-design-principles.md) | 기본 점검 기준 및 8가지 설계·작성 원칙 | accepted | 10항목 점검, 8원칙, 주석 금지, 레이아웃 실측 | — |
| [0002](0002-deletable-harness-working-bots-and-rust-core.md) | 삭제 가능한 하네스, 동작하는 봇, 순수 Rust 코어 및 계약 정합 결정 | accepted | Class A 영구 코어와 Class B 삭제 가능 하네스를 나누고 계약 정합 결정을 고정 | §3은 0006이 `server-rs/`에 한해 부분 대체 |
| [0003](0003-ui-copy-and-naming.md) | UI 문구와 명칭 기준 | accepted | 화면 문구와 이름 짓기 기준 | — |
| [0004](0004-bot-templates-routing-coding-delegation-and-channels.md) | 봇 템플릿·모델 라우팅·코딩 위임 단일 코어 경화·채널 보안 및 업스트림 동기화 결정 | accepted | 봇 템플릿, 모델 라우팅, `af` 위임, 채널 보안 | §2.5(업스트림 동기화)는 0006이 대체 |
| [0005](0005-unified-product-ia-conversational-bots-and-invisible-core.md) | 단일 제품 IA, 지속 대화형 봇, 프로젝트 경계 없는 봇·스킬 및 비가시 코어 경계 | accepted | 하나의 제품 IA와 대화형 봇, 코어를 화면에 드러내지 않는 경계 | — |
| [0006](0006-end-codeden-upstream-and-strangler-rust-api-migration.md) | CodeDen 업스트림 동기화 종료 및 Strangler Fig 기반 격리 Rust API(`server-rs/`) 단계적 이관 | accepted | upstream 추종 종료, TS 서버를 `server-rs/`로 단계 이관. TS 서버 은퇴는 `1c2b7368e`에서 끝남 | 0002 §3 부분 대체, 0004 §2.5와 `IMPLEMENTER-GUIDE.md` §2.2 대체 |
| [0007](0007-openbot-custom-workflow-evaluation.md) | 외부 커스텀 워크플로 설계 기능 도입 여부 평가 | accepted | 외부 오픈소스의 워크플로 설계 기능을 들일지 평가한 기록 | — |
| [0008](0008-design-system-ssot-and-shared-components.md) | 디자인 시스템 단일 진실 공급원(SSOT) 및 교차 화면 공용 컴포넌트 원칙 | accepted | Web·GPUI 토큰과 공용 컴포넌트를 한 곳에 둔다 | — |
| [0009](0009-live-model-discovery-role-prompts-and-schedule-calendar.md) | 무턴 실시간 모델 탐색, 워크플로우·단계별 모델 라우팅, 역할 프롬프트 주입, 스케줄 캘린더 및 빈 워크스페이스 상태 | accepted | 모델 탐색, 단계별 라우팅, 역할 프롬프트, 일정 화면 | "매 턴 system 주입" 문구는 0015가 개정 |
| [0010](0010-skills-over-mcp-central-distribution.md) | MCP 스킬은 서명된 배포 채널이고, 실행은 고정된 바이트로만 한다 | accepted | 스킬 배포는 서명된 MCP 채널, 실행은 고정 바이트 | — |
| [0011](0011-agy-routing-through-per-turn-desk-mcp-tools.md) | agy 봇의 위임·룸 전달은 턴마다 여는 Desk MCP 도구로만 받는다 | accepted (2026-12-05, `proposed`에서 변경) | agy 패스의 위임·룸 전달을 응답 태그가 아닌 Desk MCP 도구 호출로 받는다 | — |
| [0012](0012-unified-agent-instructions-and-workspace-permission-defaults.md) | AgentFlow 단일 공통 지침(`INSTRUCTIONS.md`) SSOT 및 워크스페이스 권한 기본값(옵션 1) | accepted | 공통 지침 파일 하나와 워크스페이스 권한 기본값 | "매 턴 system 주입" 문구는 0015가 개정 |
| [0013](0013-provider-adapter-interface-and-registry.md) | 프로바이더는 정적 레지스트리와 계약 어댑터로만 추가한다 | accepted | 프로바이더 추가 경로를 정적 레지스트리와 어댑터로 한정 | — |
| [0014](0014-declarative-architecture-ci-and-self-improvement-rules.md) | 선언형 아키텍처·개발패턴 CI 자동 검증 및 자가개선 규칙 제안 (`af-arch-lint`) | accepted | 아키텍처 규칙을 선언하고 `af-arch-lint`로 검사 | — |
| [0015](0015-prompt-cache-and-context.md) | 프롬프트는 정적 층과 턴 층으로 나누고, 전달·점유·재시드는 관측한 값으로만 판정한다 | accepted | 프롬프트 층 분리와 관측값 기반 판정 | 0009·0012의 "매 턴 system 주입" 문구 개정 |
| [0016](0016-pm-readonly-briefing-mcp-and-codemode-experiments.md) | PM 봇 공통 읽기 전용 브리핑 MCP(`afdesk_ro`)와 Codex·Pi Code Mode 실험 경계 | accepted | PM 봇용 읽기 전용 MCP와 Code Mode 실험 경계 | — |
| [0017](0017-ops-hardening-cache-hygiene-and-eval-boundaries.md) | 운영 진단 경계, 아키텍처 CI 강제, 프롬프트 캐시 위생, QA 노드 격리 및 스킬 평가 상한 | accepted | 읽기 전용 진단, CI Stage 9 아키텍처 검사, 캐시 위생, 평가 상한 | — |
| [0018](0018-live-mobile-qa-pairing.md) | 모바일 연결 QA는 두 네이티브 앱에서 실제 Desk 프로젝트를 조회해야 통과한다 | accepted | 모바일 QA는 실기기·실제 조회로만 통과 | — |
| [0019](0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md) | 플랫폼 공식 기술 스택 확정(Rust · GPUI · Web · 네이티브 모바일) 및 제품 Python 금지 정책 | accepted | 공식 스택 확정, 제품 Python 금지(`deploy/vm/`의 인라인 `python3` 잔여분은 ADR §2.2)·개발용 `.py`는 정확한 경로만 허용 | — |
| [0020](0020-production-runtime-stability-and-release-verification.md) | 프로덕션 런타임 안정성, 이식 가능한 최적화, 경계·장애 시험 및 통합 후 릴리스 검증 관문 | accepted | 패닉 금지, 이식 가능한 최적화, 장애 시험, 릴리스 검증 | — |
| [0021](0021-bot-and-room-deep-drill-policy.md) | 봇 & 그룹 대화 딥 드릴(Deep Drill) 공통 UI 및 엣지 케이스 정책 | 채택 (Accepted) | 봇·룸 딥 드릴 UI와 엣지 케이스 | — |
| [0022](0022-context-compaction-multisession-and-efficiency-gates.md) | 컨텍스트 압축, 멀티 세션 경계, 런타임 효율화 및 선결 검증 게이트 정책 | 채택 (Accepted) | 컨텍스트 압축, 멀티 세션 경계, 선결 검증 게이트 | — |
| [0023](0023-large-codebase-context-scoping-and-harness-boundaries.md) | 대규모 코드베이스 컨텍스트 스코핑, CLI 위임 및 하네스 경계 정책 | 채택 (Accepted) | 지침 스코핑, CLI 네이티브 기능 위임, 주기적 Unship | — |
| [0024](0024-scoped-bot-workspace-write.md) | 범위 지정 봇 작업 폴더 쓰기(B+ 계획) 및 격리 작업 공간 경계 | 채택 (Accepted) | 봇 쓰기를 지정 작업 폴더로 한정 | — |
| [0025](0025-room-reply-target-and-af-delegation.md) | 그룹 룸 답장 대상(`replyTarget`), 작업 공간 표시 및 `af` 코딩 코어 위임 | 채택 (Accepted) | 룸 답장 대상, 작업 공간 표시, `af` 위임 | — |
| [0026](0026-gpui-screen-gallery-and-layout-gate.md) | GPUI 화면 갤러리와 레이아웃 게이트 | 채택 (Accepted) | 화면 × 상태를 등록부 하나에 올려 창 크기 5종 × 테마 2종으로 화면 밖 숨긴 창에서 그린다. 삭제 가능한 하네스(Class B) | — |
| [0027](0027-desk-capability-flags-and-fail-closed-gate.md) | Desk 서버 기능 표지(`capabilities`)와 라우팅 전 거절 관문 | 채택 (Accepted) | 할 수 없는 경로를 표 하나로 거절하고 snapshot으로 알림 | — |
| [0028](0028-agy-first-class-provider-and-terms-boundary.md) | agy 1급 프로바이더 편입과 약관 경계 | 채택 (Accepted) | agy를 `claude`, `codex`와 같은 급으로 두고 에이전트 실행은 `agy acp` 한 경로로, 약관의 금지 사항은 코드와 CI 검사로 막는다 | — |
| [0029](0029-end-to-end-wiring-gates.md) | UI–서버 배선·계약·설정 효과 검증 관문(G1–G5) | 채택 (Accepted) | 77건 유령 기능의 4대 원인을 G1–G5 결정론적 관문(Class A)과 축소 전용 허용목록으로 막고 ADR-0027 기능 표지와 ADR-0026 갤러리를 재사용한다 | — |
| [0030](0030-leader-delegation-bridge.md) | 터미널 코디네이터 위임 브리지(`af-leader-mcp`) 및 Class A/B 경계 | 폐기 / 선제 Unship (Unshipped) | 체크아웃 바깥 `Bash` 없는 Claude 코디네이터 우선 지원을 위해 7-동사 로컬 `stdio` MCP 브리지(`af-leader-mcp`)를 두었으며, 2026-12-09 `HD-3 (가)` 소유자 승인으로 선제 Unship하고 `afdesk_pm` 계약·롤아웃으로 대체 | `afdesk_pm` 계약 (`CONTRACTS.md` §18.4, 2026-12-09 선제 Unship) |
| [0031](0031-core-skill-mcp-desk-integration.md) | Core `af skill mcp --pin-manifest` Desk 연결 (PR 3) | proposed | Desk 세션·봇 턴을 단일 코어 `af skill mcp --pin-manifest` stdio MCP로 연결하고 필수 스킬 전체 인라인과 `AFDESK_B_OFF=1`/무도구/구버전 `af` 바이트 동일 폴백을 고정한다(Class B 단일 경계) | — |
| [0032](0032-readonly-staged-skill-index-and-eager-dump-unship.md) | SHA-256 해시 검증 읽기 전용 스킬 스테이징과 1줄 목차 지연 로드 전환 (`방식 A`) 및 선제 덤프 축소 | 채택 (Accepted) | 콜드 턴 `24 KiB` 선제 스킬 덤프를 `<data_dir>/skills-readonly` `0o444` 스테이징 + `extra_readable_dirs` + `<= 4 KiB` 1줄 목차로 전환하고 `NoTools`/`UnattendedReject`만 `InlineBody` 폴백 유지 | `ADR-0023` §2.5 선제 덤프 대체 |
| [0033](0033-agent-shapes-measurement-first-adoption.md) | 장기 실행 에이전트 패턴 가설의 선별 도입 — 측정 장치를 먼저 둔다 | 제안 (Proposed) | 발표 패턴은 가설로만 다루고 측정 장치 D1·D4만 관찰용으로 도입하며, 봇 쓰기 범위 계약 위반(D5)을 고친다. 저장소 트리 봇 턴에는 쓰기를 주지 않고, 읽기 전용 턴은 읽기 전용 집행을 알린 프로바이더에만 준다(H4, AGY는 거절) | — |
| [0034](0034-role-session-task-and-swarm-delegation.md) | 역할 세션의 task·swarm 위임 — 호스트 소유, 프로바이더 무관, 삭제 전제 | 제안 (Proposed) | 읽기 전용 task(Class B `afdesk_task`)와 `run.done` 완료 swarm을 나누고, PM이 고르면 호스트가 상한을 검사한다. 모델은 호출·단계마다 고르며 홈은 swarm을 시작하지 않는다 | — |
| [0035](0035-promise-ledger-and-single-policy-function.md) | 약속 원장과 단일 정책 함수 — "시험은 통과인데 실사용에서는 안 된다"의 반복을 끊는다 | 채택 (Accepted) | 완료 기준을 약속 원장의 효과 여정 통과로 바꾸고 정지·프로바이더 끄기·모델 해석·권한 축소를 순수 함수 하나로 합치며, 실패 여정 6건·부검·정책 모델(반례 0, 변이 22/22)을 근거로 둔다. 연결되지 않은 기능은 지우지 않고 숨긴다. |
| [0036](0036-room-communication-delivery-and-completion-boundaries.md) | 봇 대화방의 통신·전달·완료 경계 — 라우팅은 MCP, 전달은 다음 턴, 발신 역할은 인증 주체로 | 채택 (Accepted) | 에이전트 → 서버는 `room_route` MCP 유지, 실행 중 전달은 보류, 다음 계약 변경은 발신 역할의 인증 주체 결합(F) 다음 답장 증거 분리(B). 외부 6종 비교는 이슈 #1386 | — |
| [0037](0037-opt-in-feature-rollout-and-discovery.md) | 옵트인 기능 7묶음 롤아웃, 보안 게이트 보존 및 읽기 전용 사전 탐색 계약 | 제안 (Proposed) | `O-01`–`O-08` 명시적 옵트인·`O-09` 필수 검증 보존, `capabilities` 스키마 무변경, `GET /api/settings/feature-status`·`GET /api/lsp/status` 확장·`POST /api/personal-connections/device/discovery` 읽기 전용 사전 탐색 정의(`#2371`) | — |
| [0038](0038-customer-project-completion-checks.md) | 고객 프로젝트 완료 검사 — 승인된 명령만 실행하고, 최대 3회까지 실패를 돌려준다 | 채택 (Accepted) | 프로젝트별 옵트인·소유자 승인 `checks` 실행, 최대 3회 자동 반환, `af` 원장 무변경, 서술자 전용 판정, `redact_sensitive_text_untruncated` 8KB 절단, 전체 Class B 및 Unship 조건(`#2525`) | — |
| [0039](0039-provider-neutral-coding-workers.md) | 프로바이더 중립 코딩 작업자 — 능력으로 고르고, 못 쓰면 바꾸지 않고 이유를 보인다 | 제안 (Proposed) | 공용 등록부(`#2587`)의 `coding` 묶음과 선택 함수 하나로 코딩 작업자를 고르고, agy는 `af`가 띄우는 관리형 작업자로 연다. 말없는 대체를 없애고, 모델 없는 준비 단계·진행 루프·횟수 한도·적합성 시험·호스트 실측 기록을 슬라이스 16개로 나눈다(계약 §53). 공장에서 agy를 여는 것은 무인 사용 약관 확인이 전제다 | — |
| [0040](0040-inline-visual-reports.md) | 인라인 시각 보고서 — `render_report` MCP와 고정 A2UI Express 템플릿(B안) 채택 | 채택 (Accepted) | KPI·비교 막대·진행률·표 보고서를 턴 결속 `render_report` MCP, Rust 검증·`barBps` 계산, 고정 Express 템플릿, `assistant_message.genuiBlocks`(`presentation: "report.v1"`)로 통일하고 자유 HTML(A안)·하이브리드(C안)를 기각한다. Class B(`AFDESK_B_OFF=1`) 및 Unship 조건, `sessions.inline_reports` 기본 비활성을 정의한다 | — |
| [0041](0041-representative-pm-autonomous-orchestration.md) | 대표 PM 자율 위임 오케스트레이션 — Option A (모델별 능력 판정 + 단일 경계 Class B 조사 하네스) | 채택 (Accepted) | 모델별 `orchestration` 서술자 판정과 단일 조정 주체 상호배제(`native_spawn_enabled + desk_spawn_enabled <= 1`)로 턴 범위 읽기 전용 조사(`consult_read_only`)를 연다. `unknown`은 무조건 `direct_only`로 fail-closed하고, `K >= 2` 관리형 작업은 `plan_slices` 승인 경로를 유지한다. D22 S0-Models 5모델(반례 `0`, 변이 `53/53`), `AFDESK_B_OFF=1` Class B 격리 및 Unship 조건을 정의한다 | — |
| [0042](0042-provider-agnostic-autonomous-todo-lifecycle.md) | 프로바이더 무관 자율 Todo 수명주기 — 단일 쓰기 주체와 사용자 체크리스트 분리 | 채택 (Accepted) | AI 실행 계획(`session_todos`)과 사람 소유 체크리스트(`session_work_items`)를 분리하고 능력 서술자(`TodoTrackingCapability`)로 턴당 단일 쓰기 주체(`TodoTrackingMode`)만 고른다. `unknown`은 `observe_only`로 fail-closed하고 `expectedRevision` 보호, `run.done` 분리, `AFDESK_B_OFF=1`(`host_harness_disabled`) 및 Unship 기준을 고정한다 | — |
| [0043](0043-project-improvement-system.md) | 프로젝트 개선 | 제안 (Proposed) | 열 가지 점검을 공통 부품 일곱 개로 묶는다. 대화에서 결과를 보고 독립 검토와 소유자 승인을 거쳐 한 건만 개발 작업으로 넘긴다. [P0 구현 명세](../../design/SPEC/notes/project-improvement-p0.md) | — |
