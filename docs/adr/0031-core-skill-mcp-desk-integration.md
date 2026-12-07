---
status: proposed
date: 2026-12-07
scope: agentflow-desk (server-rs/crates/af-desk-server)
---

# ADR-0031: Core `af skill mcp --pin-manifest` Desk 연결 (PR 3)

`agentflow-core` PR 1(`#248`, `af skill mcp --pin-manifest`)과 PR 2(`#249`, `af render --mcp` 필수 인라인 + 컴팩트 인덱스 + `AFDESK_B_OFF=1` 폴백)를 `af-desk-server` 대화형 세션(`session_runner.rs`)과 봇 턴(`bot_chat_runner.rs`)에 연결하는 단일 경계 설계와 실측 근거를 기록한다. 본 PR은 `#403` `A30` 규칙에 따라 `design/SPEC/CONTRACTS.md`를 `0 B` 유지하며, 아래 미적용 계약 diff 초안에 대한 사람 승인 뒤 후속 반영한다.

## 1. 결정 요약

1. **단일 코어 `af` 동사 재사용 (별도 lazy 서버 금지)**: Desk는 별도 스킬 lazy 서버를 두지 않고 `features/af_cli/cli.rs::resolve_af_executable`로 잠긴 `af` 실행 파일만 사용한다. `<af> skill mcp --help`가 `--pin-manifest`를 지원하는 경우에만 연결한다.
2. **필수 스킬 전체 인라인 + 비필수 온디맨드 인덱스**:
   - 필수 스킬(`coding-and-review-principles`, `is_mandatory_skill_for_task == true`) 본문은 프롬프트에 **항상 전체 인라인**한다.
   - 비필수 스킬과 봇 고정 스킬은 `<<<skill-mcp <name> <sha12> <bytes>>>>` 요약 인덱스로 치환하고, `af_skills` 읽기 전용 stdio MCP 도구(`skills_list`, `skills_get`, `skill_resources_read`)로 필요할 때만 조회한다.
   - 설명 문자열은 `af_redact::redact_sensitive_text_untruncated`로 비밀 형태를 차단하고 `<`·`>`·제어·양방향 문자를 제거한 뒤 512 B UTF-8 안전 상한으로 절단한다.
3. **Fail-Closed 전체 주입 폴백**: 아래 중 하나라도 해당하면 `af_skills` MCP를 붙이지 않고 기존 전체 본문 주입과 **바이트 동일**하게 폴백한다.
   - `AFDESK_B_OFF=1` 또는 `AF_B_OFF=1`
   - `ToolProfile::NoTools`, `TurnPermissionPolicy::UnattendedReject`, `IsolationScope::AfWorker`
   - `af` 바이너리 부재·구버전(`--pin-manifest` 미지원)·프로브 실패
   - 매니페스트 생성 오류 또는 봇 고정 스킬 디스크 해시 변조
4. **프로바이더 3종 stdio 배선**:
   - `ClaudeAdapter`: `--mcp-config <0600 temp json>` + `--allowedTools mcp__af_skills__{skills_list,skills_get,skill_resources_read}` (`session_work_items_mcp` / `readonly_mcp`와 공존).
   - `CodexAdapter`: `-c mcp_servers.af_skills.{command,args,enabled_tools}` (봇 턴에서는 `--` 앞에 배치).
   - `AgyAdapter` / `agy_acp.rs`: ACP stdio `mcpServers` 항목(`name`, `command`, `args`, `env: []`) + `is_skill_mcp_permission` 읽기 전용 도구 허용.

## 2. Class A 영구 경계 vs Class B 삭제 가능 경계 (`ADR-0002 §2.3`)

- **Class A (영구 코어)**:
  - `resolve_af_executable`(`tools.lock.json` 잠금), `O_NOFOLLOW` + SHA-256 해시 검증, `AfWorker`/`NoTools`/`UnattendedReject` 차단, `0700`/`0600` 임시 디렉터리 RAII 정리, 비밀 문자열 레댁션.
- **Class B (삭제 가능 하네스 · Unship Trigger)**:
  - `server-rs/crates/af-desk-server/src/skill_mcp.rs` 및 `agent_instructions.rs::format_auto_skills_mcp_compact_section` 단일 경계로 격리한다. `AFDESK_B_OFF=1` / `AF_B_OFF=1`로 즉시 비활성화된다.
  - **Unship Trigger**: Claude·Codex·AGY가 네이티브 SEP-2640 스킬 MCP를 비대화형(`-p` / `exec` / ACP) 전 경로에서 호스트 보완 없이 동일 SHA-256 고정 보장으로 지원하고, 6개월 평가셋에서 브리지 유무 차이가 사라지면 `skill_mcp.rs`를 제거한다.

## 3. 실측 표 (오프라인 결정론 · 유료 모델 호출 0건)

### 3.1 20턴 누적 프롬프트 바이트 · 추정 토큰 (`skill_mcp_bridge_e2e::deterministic_20_turn_token_byte_comparison_across_providers`)

동일 Rust 워크스페이스 20턴 시나리오(Turn 1 + 재개 19턴, Turn 7·14 `/compact`, Turn 11 스킬셋 갱신, 필수 스킬 전체 인라인 + `loaded_receipt` 동일 유지):

| 프로바이더 | 전체 주입 (20턴) | `af_skills` MCP 컴팩트 (20턴) | 절감 바이트 | 절감률 | 추정 토큰 (`bytes/4`) |
|---|---|---|---|---|---|
| `claude` | `94,838 B` | `52,475 B` | `-42,363 B` | `-44.67%` | `23,709 -> 13,118` |
| `codex` | `72,403 B` | `30,040 B` | `-42,363 B` | `-58.51%` | `18,100 -> 7,510` |
| `agy` | `94,823 B` | `52,460 B` | `-42,363 B` | `-44.68%` | `23,705 -> 13,115` |

### 3.2 바이너리 크기 및 `[미확인]` 범위

- **바이너리 크기**: `[미확인: --release 스트립 빌드 미실행; 추가 외부 Cargo 의존성 0개, 신규 코드 ~530 비시험 줄]`
- **실제 호스트 `af skill mcp` 바이너리 E2E**: `[미확인: 현재 호스트 PATH에 af 부재, ~/Developer/Aiproject/agentFlow 체크아웃은 core#248/#249 이전 7860e265]` — 대신 결정론적 가짜 stdio `af` 서버로 JSON-RPC `initialize` / `skills_list` / `skills_get` / SHA-256 검증을 E2E 확인했다.
- **실제 유료 LLM 20턴 API 호출**: `AGENTS.md` §3에 따라 자동 시험 금지(`[미확인]`).

## 4. 미적용 `design/SPEC/CONTRACTS.md` 개정 초안 (사람 승인 대기)

본 PR은 `design/SPEC/CONTRACTS.md`를 수정하지 않았다(`0 B`). 승인 시 아래 1개 항목을 `§7.6` 접근표 아래(또는 `§26` 스킬 절)에 추가한다:

```diff
--- a/design/SPEC/CONTRACTS.md
+++ b/design/SPEC/CONTRACTS.md
@@ -710,6 +710,7 @@
 | `tailscale-remote` + 모바일 세션 | `127.0.0.1:<임시포트>` ← `tailscale serve` | 폰 네이티브 앱 | bearer 세션(`Host == boundHost`) | 기존 모바일 기능 + QA 요청 조회·승인(§27.2) | 기존 거절 목록 + `/api/qa-node/*` |
 | `tailscale-remote` + `qa:node` 세션 (새로) | 같은 리스너 | Mac의 QA 노드 | bearer 세션(범위 `qa:node`) | `/api/qa-node/*`, `GET /api/health` | 그 밖 전부(WebSocket ticket 포함) |
 | `desk-skills` (옵트인 `--listen-local`) | 루프백 IP 리터럴의 `<포트>`만(비루프백 거절) | Desk 동기화기(`af-skills-sync`) | bearer 토큰: 서버는 `DESK_SKILLS_TOKEN`, 동기화기는 `<home>/skills-sync.json`의 `tokenEnv`가 가리키는 환경 변수. `Host` 루프백, `Origin` 거절, `MCP-Protocol-Version: 2026-07-28`·`Mcp-Method`·`Mcp-Name` 대조 | `server/discover`, `skills/list`, `skills/get`, `resources/read`, `resources/list`, `ping`(읽기 전용) | QA 조회·실행, 게시·삭제, Desk DB, 봇 토큰, 그 밖의 모든 메서드 |
+| `af_skills` (`af skill mcp --pin-manifest`, stdio) | 자식 프로세스 stdio 전용(네트워크 바인딩 0) | Desk 대화형 세션(`Session`)·봇(`Bot`) 프로바이더(`claude`, `codex`, `agy`) | `tools.lock.json`/`AF_BIN` 잠금 `af` + 턴별 `0600` 핀 매니페스트 SHA-256 검증(`O_NOFOLLOW`), `AfWorker`·`NoTools`·`UnattendedReject`·`AFDESK_B_OFF=1`·`AF_B_OFF=1` 시 미첨부 및 전체 본문 폴백 | `skills_list`, `skills_get`, `skill_resources_read` (읽기 전용; 필수 스킬은 프롬프트 전체 인라인 유지) | 원장/파일 쓰기, 네트워크, 호스트 스킬 폴더 접근, `AfWorker` 런 번들 우회 |
```
