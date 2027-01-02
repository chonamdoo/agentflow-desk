---
status: accepted
date: 2026-12-07
scope: agentflow-desk (server-rs/crates/af-desk-server)
---

# ADR-0031: Core `af skill mcp --pin-manifest` Desk 연결 (PR 3)

`agentflow-core` PR 1(`#248`, `af skill mcp --pin-manifest`)과 PR 2(`#249`, `af render --mcp` 필수 인라인 + 컴팩트 인덱스 + `AF_B_OFF=1` 폴백)를 `af-desk-server` 대화형 세션(`session_runner.rs`)과 봇 턴(`bot_chat_runner.rs`)에 연결하는 단일 경계 설계와 실측 근거를 기록한다. 승인된 `design/SPEC/CONTRACTS.md` §7.6 접근표 행을 본 PR에 반영한다.

## 1. 결정 요약

### 2026-12-31 개정 · #4794

`CONTRACTS.md` §7.6의 작업자별 조회 규칙이 아래 초기 결정보다 우선한다. 단일 코어·필수 인라인·직접 지정·기존 도구 제한은 유지한다. 선택형 본문을 먼저 보내는 폴백과 턴마다 모든 파일을 복사하는 방식은 퇴역 대상이다. 조회가 불가능하면 사유만 표시한다. 등록된 모든 어댑터는 동일하게 격리·승인·예산·철회 시험을 거친다. 스킬 조회가 PM 결과 제출 권한을 열지 않는다.

### 2027-01-01 · #4779 PM 작업 세션의 읽기 전용 스킬 목록

소유자가 `CONTRACTS.md`의 작업자별 스킬 조회 6항에 PM 작업 세션 예외를 두기로 결정했다. PM이 자동으로 시작한 턴은 사람이 없는 턴이라 선택형 스킬 목록이 항상 막혔고, 작업자가 절차를 고른다는 #4779의 목표가 이 경로에서 이뤄지지 않았다.

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| 현행 유지 | 없음 | 권한 변화가 없다 | 사용자가 작업자 대화에 직접 메시지를 보낼 때만 고를 수 있다 |
| **PM 작업 세션만 예외 (채택)** | `ResolvedPermission::allows_skill_mcp`의 세션 판정 | 승인된 항목만 읽기 전용으로 준다. 다른 무인 제한은 그대로다 | 사람이 없는 턴에 읽기 통로가 하나 늘어난다 |
| 무인 턴 전체 허용 | 자동화·예약·일반 세션까지 | 규칙이 단순하다 | 승인된 PM 작업과 무관한 턴까지 열린다 |

- **Class A:** 예외는 승인된 계획의 진행 중인 PM 작업에 묶인 세션으로 한정한다. 철회, 완료, 멈춤, 승인 때의 `estop_epoch`와 지금 값이 다른 경우(유지, `server-rs/crates/af-desk-db-sessions/src/pm_swarm/work.rs:2527-2528`·`CONTRACTS.md:839`·`ADR-0035 §11.1`; 전역 E-Stop만 `#5237`로 폐기 결정됐으며 PR 3 이행 전까지 기존 차단을 유지한다), 지난 시도, 보관·삭제된 작업 세션·부모 PM 대화·프로젝트는 제외한다. 턴 시작, 재시도, 재개 기록을 새로 만들 때 다시 확인한다. 같은 작업의 완료 검사 후속 턴은 같은 작업자가 이어서 하는 일이라 포함한다. 조회에 실패하면 붙이지 않는다. 외부 MCP, 쓰기, 발송, 승인 질문의 무인 제한과 PM 설정 상속 금지는 바뀌지 않는다.
- **끄기:** `AF_B_OFF=1`·`AFDESK_B_OFF=1`이면 이 예외도 꺼진다.

### 2027-01-01 · #4781~#4783 작업별 스킬 근거 조회 계약

`CONTRACTS.md` §26.7·§54.8의 호환 규칙을 따른다. 새 HTTP 경로·새 범용 이벤트·새 DB 원장 표를 만들지 않고, 기존 `GET /api/sessions/:id/work-tasks/:taskId` 응답(및 각 `attempts[]` 원소)에 선택 필드 `skillEvidence`(schema `1`)만 추가한다.

- **데이터 경계:** 기존 `events`의 `provider.model_telemetry`(`skillObservation` schema `1` 및 `#4900` `ProductSkillCatalogObservation`)만 투영한다. 오프라인 평가(`#4901`, `skill_eval/ablation.rs`) 결과는 런타임 근거에 섞지 않는다. `desk-work-tasks/1` 목록 응답과 `revision`, `/ws` `work_tasks` 이벤트는 바꾸지 않는다.
- **일치·차단:** `PmWorkTask` 검증 후 `(projectId, sessionId, turnId)`가 정확히 일치하는 최신 이벤트만 쓴다. 누락·불일치·비공개 지난 시도·구형 응답은 `"미확인"`(`unobservable`)으로 두고 이전 턴·이전 시도·다른 계획·다른 프로젝트의 성공을 재사용하지 않는다. 재연결 시 상세 조회를 다시 호출하고 연결 가드와 식별자 일치 검증을 통과한 응답만 표시한다.
- **공개 허용 목록:** 호스트가 본문을 전달한 경우(`bodyStatus == "delivered"`)에만 출처·버전·승인 버전·바이트 수·본문 해시를 담는다. 참고 파일 바이트 수는 `referenceStatus == "delivered"`일 때만 담는다. 직접 지정한 본문이 실제로 프롬프트에 실리고 전송된 경우(`deliveryChannel == "inline_body"`, `promptDispatched`, `bodyDeliveredToWorker`)에도 검증한 출처와 버전만 함께 표시한다. 같은 이름이어도 직접 전달과 호스트 응답은 구분한다. 전송은 읽기나 사용을 증명하지 않는다. 정상 종료의 권한 회수로 전달 상태를 바꾸지 않으며 진행 중인 요청이 있으면 호스트의 미확인 또는 실패 판정을 따른다(`#4900`). 원문 본문·경로·제어/양방향/숨김 문자·자격 증명·원본 `events[]`·내부 `attemptId`·내부 추론은 제외한다.
- **Class A / Class B:** 권한·프로젝트 범위(`may_see`)·식별자 일치·원문/경로 제외·미확인 기본값·완료 판정(`run.done`/사람 선택·승인) 분리는 Class A다. `skill_mcp.rs` 카탈로그 관측은 기존 Class B 경계(`AF_B_OFF=1`·`AFDESK_B_OFF=1`)를 유지한다. 끈 뒤 시작한 작업은 새 전달 성공을 기록하지 않는다. 이전 시도의 증거는 해당 시도에서만 읽는다.
- **남은 격차 (`[미구현]`):** `선택형 미지원` vs `결과 제출 불가` 세부 구분 값과 실패 작업 1건 전용 `retry` 쓰기 경로는 현행 `pm_work_view.rs`·`routes_batch3/work_tasks.rs`에 없다.

### 초기 결정과 구현 근거

1. **단일 코어 `af` 동사 재사용 (별도 lazy 서버 금지)**: Desk는 별도 스킬 lazy 서버를 두지 않고 `af_exec.rs`의 `resolve_af_executable`로 잠긴 `af` 실행 파일만 사용한다. `<af> skill mcp --help`가 `--pin-manifest`를 지원하는 경우에만 연결한다.
2. **필수 스킬 전체 인라인 + 비필수 온디맨드 인덱스**:
   - Desk 세션에서 사용자가 `coding-and-review-principles`를 선택하고 `is_mandatory_skill_for_task == true`이면 MCP를 연결할 때 본문 전체를 프롬프트에 넣는다. 선택 기준은 §5를 따른다.
   - 비필수 스킬과 봇 고정 스킬은 `<<<skill-mcp <name> <sha12> <bytes>>>>` 요약 인덱스로 치환하고, `af_skills` 읽기 전용 stdio MCP 도구(`skills_list`, `skills_get`)로 필요할 때만 조회한다(동반 파일은 MCP `resources/read` 사용; 2026-12-09 `HD-CM1`에서 미존재 `skill_resources_read` 정리).
   - 설명 문자열은 `af_redact::redact_sensitive_text_untruncated`로 비밀 형태를 차단하고 `<`·`>`·제어·양방향 문자를 제거한 뒤 512 B UTF-8 안전 상한으로 절단한다.
3. **Fail-Closed 폴백과 `AF_B_OFF=1` vs `AFDESK_B_OFF=1` 분리**:
   - 아래 중 하나라도 해당하면 `af_skills` MCP를 붙이지 않고 기존 전체 본문 주입과 **바이트 동일**하게 폴백한다.
     - `AF_B_OFF=1` (코어 Class B 스위치)
     - `ToolProfile::NoTools`, `TurnPermissionPolicy::UnattendedReject`, `IsolationScope::AfWorker`
     - `af` 바이너리 부재·구버전(`--pin-manifest` 미지원)·프로브 실패
     - 매니페스트 생성 오류 또는 봇 고정 스킬 디스크 해시 변조
   - `AFDESK_B_OFF=1`(Desk 전역 Class B 끄기, `#352 F2` / `ADR-0023 §2.5 #3`)은 `af_skills` MCP를 미첨부할 뿐 아니라 대화형 세션의 Class B 선제 자동 스킬 덤프(`[Auto-Loaded Stack Skills]` 및 영수증)도 함께 비활성화해 `0 B`로 유지한다(Class A `INSTRUCTIONS.md`와 봇 기존 지시문은 유지).
4. **프로바이더 3종 stdio 배선**:
   - `ClaudeAdapter`: `--mcp-config <0600 temp json>` + `--allowedTools mcp__af_skills__{skills_list,skills_get}` (`session_work_items_mcp` / `readonly_mcp`와 공존).
   - `CodexAdapter`: `-c mcp_servers.af_skills.{command,args,enabled_tools}` (봇 턴에서는 `--` 앞에 배치).
   - `AgyAdapter` / `server-rs/crates/af-desk-server/src/agy_acp.rs`: ACP stdio `mcpServers` 항목(`name`, `command`, `args`, `env: []`) + `is_skill_mcp_permission` 읽기 전용 도구 허용.

## 2. Class A 영구 경계 vs Class B 삭제 가능 경계 (`ADR-0002 §2.3`)

- **Class A (영구 코어)**:
  - `resolve_af_executable`(`tools.lock.json` 잠금), `O_NOFOLLOW` + SHA-256 해시 검증, `AfWorker`/`NoTools`/`UnattendedReject` 차단, `0700`/`0600` 임시 디렉터리 RAII 정리, 비밀 문자열 레댁션.
- **Class B (삭제 가능 하네스 · Unship Trigger)**:
  - `server-rs/crates/af-desk-server/src/skill_mcp.rs` 및 `agent_instructions.rs::format_auto_skills_mcp_compact_section` 단일 경계로 격리한다. `AF_B_OFF=1`은 `af_skills` 브리지만 끄고 전체 본문 주입으로 폴백하며, `AFDESK_B_OFF=1`은 `af_skills` 브리지와 세션 선제 자동 스킬 덤프(`#352 F2`)를 함께 끈다.
  - **Unship Trigger**: Claude·Codex·AGY가 네이티브 SEP-2640 스킬 MCP를 비대화형(`-p` / `exec` / ACP) 전 경로에서 호스트 보완 없이 동일 SHA-256 고정 보장으로 지원하고, 6개월 평가셋에서 브리지 유무 차이가 사라지면 `server-rs/crates/af-desk-server/src/skill_mcp.rs`를 제거한다.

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
- **실제 `af skill mcp` 바이너리 E2E**: 결정 당시에는 못 했다. 결정론적 가짜 stdio `af` 서버로 JSON-RPC `initialize` / `skills_list` / `skills_get` / SHA-256 검증을 E2E 확인했다.
- **실제 유료 LLM 20턴 API 호출**: `AGENTS.md` §3에 따라 자동 시험 금지(`[미확인]`).

## 4. 접근표

`af_skills`의 접근 범위와 거절 조건은 `design/SPEC/CONTRACTS.md` §7.6이 정본이다. 여기에는 사본을 두지 않는다.

## 5. 직접 지정한 스킬의 선택 ([#2088](https://github.com/chonamdoo/agentflow-desk/issues/2088), ADR-0032에서 옮김)

- Desk는 사용자가 `/skill:coding-and-review-principles` 또는 세션 고정 목록(`startMeta.pinnedSkills`)으로 지정할 때만 이 스킬을 선택한다. 선택형 후보에서는 처음부터 뺀다.
- 사용자가 지정한 순서를 지킨다. 자동 로드를 꺼도 프로젝트 지침과 직접 지정한 스킬은 유지한다. `AFDESK_B_OFF=1`은 스킬 전달 전체를 끈다.
- 프로젝트의 `.agent-flow/INSTRUCTIONS.md`에는 실패를 알리는 방식, 실패 시 금지할 상태 변경, 여러 오류가 겹칠 때의 검사 순서를 명시한다. 해당 동작은 프로젝트 시험으로 확인한다. 프로젝트별 실패 규칙을 공통 프롬프트에 복사하지 않는다.
- **까닭:** 비교 실험에서 일반 원칙 8개와 점검 10개를 추가해도 채점 결과가 같았다. 같은 점수를 받은 구현도 실패 반환값을 다르게 처리했다. 이 결과만으로 모든 작업에서 원칙의 효과를 판단할 수 없다.
- **지우는 조건:** 이 선택 정책은 Desk 세션의 Class B 보완이다. 공용 선택기가 직접 지정한 스킬과 자동 후보를 구분할 수 있게 되면 SK-2와 SK-5를 확인한 뒤 Desk의 별도 후보 처리를 제거한다. 명령줄 검증기와 스킬 원본은 그대로 둔다.

## 6. 본문을 미리 넣지 않는 까닭 (ADR-0032에서 옮김)

첫 턴마다 스킬 본문을 최대 24 KiB까지 미리 넣는 방식을 버렸다. 과제 4개를 비교군마다 한 번씩 실행한 결과다(2026-12-08, 총 12회, 숨김 시험 65개와 팀 규칙 17개).

| 비교군 | 과제 통과 | 팀 규칙 준수 | 평균 첫 입력 토큰 | 평균 시간 |
|---|---:|---:|---:|---:|
| 스킬 없음 | 0 / 4 | 0 / 17 | 24,693 | 81.6초 |
| 본문을 미리 넣음 | 2 / 4 | 12 / 17 | 32,780 | 144.3초 |
| 목차만 주고 필요할 때 읽음 | 4 / 4 | 17 / 17 | 24,995 | 83.7초 |

긴 스킬은 예산 때문에 본문의 약 80%가 잘렸다. 과제 수가 적으므로 이 표는 방향의 근거로만 쓴다.

그때 고른 방법은 모든 스킬을 `<data_dir>/skills-readonly/`에 읽기 전용으로 복사하고 경로를 알려 주는 것이었다. #4819에서 세션 경로를 `af_skills` 조회로 바꿨고, 지금 세션은 이 폴더를 만들지 않는다(`server-rs/crates/af-desk-server/src/session_runner.rs`의 `staged_skills_dir`는 늘 `None`이다). 폴더를 만드는 함수 `ensure_readonly_staged_skills_dir`(`server-rs/crates/af-desk-server/src/agent_instructions.rs`)는 이제 시험만 쓴다. AGY 샌드박스가 이 폴더의 읽기를 허용하는 줄은 운영 코드에 남아 있다(`server-rs/crates/af-desk-server/src/agy_acp.rs`가 넘기는 `READONLY_STAGED_SKILLS_DIR_NAME`, `server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs`의 `staged_skills_dir_name`). 함수를 지울 때 이 허용과 시험도 함께 지운다.
