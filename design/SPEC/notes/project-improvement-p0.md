# 프로젝트 개선 P0 구현 명세

[ADR-0043](../../../docs/adr/0043-project-improvement-system.md)에 따라 **Git이 없는 프로젝트에서 봇의 원본 쓰기부터 막는다.** 허용된 기록을 읽고 후보를 최대 3건까지 제안한다. 독립 검토를 통과한 1건을 소유자가 승인하면 범용 행동이나 코드 위임으로 보낸다. 신규 명령과 필드, 아래 시나리오는 구현 제안이다. 기준 커밋 `d4d3b7960e`에서 실행한 결과가 아니다.

각 번호를 하위 이슈 하나, 브랜치 하나, PR 하나로 진행한다. **P0-00a는 단독 긴급 PR로 먼저 배포한다.** P0-00b에서 용도별 실행 범위와 화면을 연결한다. P0-01~03은 로컬 측정, P0-04는 읽기 전용 보고를 맡는다. P0-05와 06을 통과하기 전에는 개선 보고서에서 변경을 시작할 수 없다. 기기 수집기와 자동 배정, 세 설정의 통합 화면은 P1에서 연다.

## 0a. P0-00a Git이 없는 프로젝트의 원본 쓰기 차단

**범위는 Rust의 봇 작업 폴더(`cwd`) 판정, [ADR-0024](../../../docs/adr/0024-scoped-bot-workspace-write.md) §2.3·§2.5 부분 개정과 단위 시험 세 묶음뿐이다.** §25.3 개정, `projectMode`, DB와 앱 변경을 기다리지 않는다. [ADR-0043 §1.2](../../../docs/adr/0043-project-improvement-system.md#12-p0에서-고칠-네-가지-문제) 1번을 실제 사용자 자료가 없는 임시 폴더에서 먼저 재현한다.

1. **격리 여부를 판정한다.** 서버가 결정한 연결 여부와 경로 출처를 `workspace_isolation`에 전달한다. 입력 경로와 심볼릭 링크를 푼 경로를 모두 검사한다. 기존 `RepoTree` 판정이 우선이다. Git이 없어도 프로젝트에 연결한 폴더와 그 하위 경로는 `BotCwdKind::Unverified`로 분류한다. 경로가 일치하지 않거나 출처를 모를 때도 격리 공간으로 인정하지 않는다.
2. **사전 검사와 실행 직전에 같은 기준을 쓴다.** 해당 봇·방·세션에 배정한 격리 경로만 `Isolated` 후보로 둔다. 아직 만들지 않은 예상 경로만으로 쓰기를 허용하지 않는다. 실행 직전에 실제 디렉터리와 연결 상태를 재확인한다. 캐시한 판정으로 더 넓은 권한을 주지 않는다.
3. **기존 봇에도 즉시 적용한다.** `Isolated → BotWorkspaceWrite` 행은 §2.3의 쓰기 조건을 충족한 격리 공간에만 남긴다. 저장된 `writeMode=workspace_write`는 바꾸지 않는다. Git이 없는 프로젝트 폴더에서는 첫 호출부터 `ResolvedPermission::for_bot`으로 낮춘다. Claude·Codex는 읽기 전용, 읽기 전용 잠금이 꺼진 AGY는 실행 전 거절이다. 기존 `workspace_unverified`는 격리 공간임을 확인하지 못했다는 뜻이다. 새 응답 열거값을 만들지 않는다.

### 권한 판정과 전달 경로

아래는 기준 커밋의 위치다. 구현자는 판정을 만드는 곳과 그 값을 읽는 곳을 구분한다.

| 확인할 곳 | 역할 |
|---|---|
| `server-rs/crates/af-desk-server/src/workspace_isolation.rs:412-416,436-456,480-499` | `BotCwdKind`와 예상·실제 경로 판정에 연결 여부를 반영한다. |
| `server-rs/crates/af-desk-server/src/providers/mod.rs:638-663,684-724,2640-2651,2664-2709` | `resolve_bot_turn_permission` 한 곳에서 쓰기를 제한한다. 기존 사유와 읽기 전용 잠금을 적용한다. |
| `server-rs/crates/af-desk-server/src/bot_chat_runner.rs:714-734,3005,5469-5509,5538` | 1:1 대화의 `planned_turn_cwd`가 반환한 연결 여부를 사전 검사와 실행에 함께 전달한다. |
| `server-rs/crates/af-desk-server/src/session_runner.rs:7363-7377,7398-7404` | 세션의 프로젝트 연결 여부를 `@봇` 권한 계산 전에 확인한다. |
| `server-rs/crates/af-desk-server/src/bot_shared.rs:645-666` | `BotChatOrigin::Session`의 전달값과 실행 경로를 다시 대조한다. |
| `server-rs/crates/af-desk-server/src/room_runner.rs:1583,2115,3081-3098,3192-3200,3884,6276-6277` | 방 전용 격리 경로와 단일 대상 턴의 쓰기 조건을 유지한다. |
| `server-rs/crates/af-desk-server/src/bot_write_scope.rs:18-35,168,193-205`, `server-rs/crates/af-desk-server/src/bot_answer.rs:88-99` | `effectiveWriteScope.direct`와 응답 가능 여부가 실행 판정과 일치해야 한다. |
| `server-rs/crates/af-desk-server/src/bot_chat_runner/visual_decision.rs:141-149` | 격리 공간에서만 여는 시각 판단 경로도 확인한다. |
| `server-rs/crates/af-protocol/src/bots.rs:8-36`, `server-rs/crates/af-protocol/src/lib.rs:63` | `BotWriteScopeReason`과 `read_only`·`unavailable` 응답 형식을 유지한다. |

다음 참조는 형식 호환을 확인하는 목록이다. 긴급 PR의 수정 범위에 넣지 않는다.

| 구분 | 기준 커밋의 참조 |
|---|---|
| 서버의 기존 시험 입력 | `server-rs/crates/af-desk-server/src/providers/claude.rs:3844`, `server-rs/crates/af-desk-server/tests/codebase_gardener_bot_e2e.rs:466,485`, `server-rs/crates/af-desk-server/tests/external_mcp_installs_e2e.rs:419,592`, `server-rs/crates/af-desk-server/tests/s8_bundle_4/bot_resume_reseed_e2e.rs:2095-2103`, `server-rs/crates/af-desk-server/tests/s8_bundle_4/provider_conformance.rs:2286` |
| 웹 형식 생성과 표시 | `server-rs/crates/af-desk-tools/src/ts_contracts.rs:221`, `server-rs/crates/af-desk-tools/tests/ts_contracts.rs:110`, `app/apps/web/src/generated/contracts/bots.ts:5`, `app/apps/web/src/generated/contracts/index.ts:1`, `app/apps/web/src/components/bots/bot-write-scope.ts:84-103` |
| Mac 형식과 표시 | `experiments/desk-gpui/crates/desk-protocol/src/lib.rs:120`, `experiments/desk-gpui/crates/desk-gpui/src/bots_pane.rs:378-388`, `experiments/desk-gpui/crates/desk-gpui/src/gallery/fixtures/bots_chat.rs:256,270` |
| Mac 기존 시험 | `experiments/desk-gpui/crates/desk-protocol/src/bots.rs:4230`, `experiments/desk-gpui/crates/desk-protocol/tests/bots_write_scope_real_server_e2e.rs:291`, `experiments/desk-gpui/crates/desk-pane-bots/src/lib.rs:156`, `experiments/desk-gpui/crates/desk-gpui/tests/bot_write_scope_real_server_journey.rs:294` |

### 긴급 PR 수락 시험

Git이 없는 프로젝트 폴더를 연결한다. 기존 단위 시험에서 원본 폴더, 하위 폴더, 링크 별칭과 검사 뒤 바뀐 경로를 확인한다. 1:1 대화와 쓰기 가능 세션의 멘션에 쓰기 인자가 없어야 한다. 반대로 서버가 만든 격리 공간에서는 기존 조건을 충족한 단일 대상 방과 1:1 대화의 쓰기가 유지돼야 한다. 보호를 빼면 원본 사례가 실패해야 한다.

```sh
python3 tools/dev-check.py server -p af-desk-core --lib workspace_isolation::tests
python3 tools/dev-check.py server -p af-desk-providers --lib providers::tests
python3 tools/dev-check.py server -p af-desk-bots --lib room_runner::tests
```

## 0b. P0-00b 프로젝트 용도, 코딩 범위와 문서 승인

**아래 내용은 계약 개정안이다.** [구현 안내 §8](../IMPLEMENTER-GUIDE.md#8-설계-변경-절차)에 따라 `design-change`로 §25.3, §26, §28의 승인과 정본 반영을 마친 뒤 구현한다. [ADR-0005 D1](../../../docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md)도 일반 프로젝트의 탭과 주소 연결에 한해 부분 개정한다. 이 절차는 P0-00a의 배포 조건이 아니다.

### 저장과 업그레이드

신규 `server-rs/crates/af-desk-db/migrations/20261229000000_project_mode/migration.sql`에 다음 변경을 한 트랜잭션으로 적용한다. 기존 `is_git_repo`는 정수다(`server-rs/crates/af-desk-db/migrations/20261115061102_project_is_git_repo/migration.sql:1`).

```sql
ALTER TABLE projects ADD COLUMN project_mode TEXT NOT NULL DEFAULT 'general'
  CHECK (project_mode IN ('coding', 'general', 'mixed'));
ALTER TABLE projects ADD COLUMN code_scope_globs TEXT;
UPDATE projects SET project_mode = CASE WHEN is_git_repo = 1 THEN 'coding' ELSE 'general' END;
```

- **기존 행**은 보관한 프로젝트까지 한 번만 채운다. `is_git_repo = true`이면 `coding`, `false`이면 `general`이다. `agentflow-desk` 같은 기존 Git 프로젝트의 `작업 · PR`과 권한이 있는 코드 위임을 유지한다. 재시작, Git 새로고침, 재등록은 소유자가 저장한 값을 덮어쓰지 않는다.
- **신규 등록**은 `POST /api/projects`에서 용도를 생략하면 서버가 확인한 Git 상태로 한 번만 정한다. `af project add`로 처음 등록한 저장소는 `coding`이다. 빈 프로젝트는 아래 §25.3의 기본값을 쓴다. `projectless`는 저장하지 않는다.
- **혼합 범위**는 `code_scope_globs`에 비어 있지 않은 JSON 문자열 배열로 저장한다. 예를 들어 `["src/**"]`는 프로젝트 루트 아래 `src/`의 파일만 가리킨다. 절대 경로, 빈 패턴, `..`, 루트 밖으로 연결되는 링크는 거절한다. 실제 대상 경로를 정규화해 검사한다. 다른 용도에서는 이 열을 SQL `NULL`로 비운다.
- **읽기와 쓰기**는 `ProjectRecord`, `PROJECT_SELECT`, 행 변환, 생성·수정문을 함께 바꾼다(`server-rs/crates/af-desk-db-core/src/models.rs:83-90`, `server-rs/crates/af-desk-db-core/src/handle.rs:23,510`, `server-rs/crates/af-desk-db/src/write.rs:444,488-505,528-556,580,818-826`).
- **요청**은 `POST /api/projects`와 `PATCH /api/projects/{id}`에 `projectMode?: "coding" | "general" | "mixed"`, `codeScopeGlobs?: string[] | null`을 추가한다. 기존 프로젝트의 용도와 범위는 소유자만 변경할 수 있다. 두 값을 한 번에 저장한다. 수정 요청에 두 필드가 모두 없으면 기존 값을 유지한다. 혼합으로 바꿀 때는 범위가 필수다. 다른 용도에서는 범위를 생략하거나 `null`로 보낸다. 유효하지 않은 조합이나 값을 보내면 `400 invalid_request`다.
- **목록과 재조회**는 `Registry::load`와 `Registry::snapshot`에서 `af` 등록 목록이 비었거나 다른 저장소만 있어도 Desk의 일반 프로젝트를 포함한다. 기존 경로와 공개 ID 대응 규칙으로 중복을 제거한다. 보관·열람 제한을 유지하고 `af` 등록이나 위임권을 만들어 내지 않는다(`server-rs/crates/af-desk-server/src/features/read_api/registry.rs:64-72,111-169,172-185`).

### §25.3 개정안 · `POST /api/projects/empty`

현행 동작은 `design/SPEC/CONTRACTS.md:1706-1722`와 `server-rs/crates/af-desk-server/src/routes_batch2/empty_project.rs:58-82,85-106,227-258`에 있다. 요청은 `{name: string, parentDir?: string | null, projectMode?: "coding" | "general"}`로 확장한다. `mixed`는 생성 뒤 범위를 정해 변경한다. `mixed`, `null`이나 알 수 없는 용도는 폴더를 만들기 전에 `400 invalid_request`로 거절한다.

1. **공통 검사**는 기존 `project-add` 권한을 먼저 확인한다. 소유자와 프로젝트 제한이 없는 `mobile:standard`만 허용한다. 제한된 `mobile:standard`는 `403 project_add_restricted`, `mobile:readonly`는 `403 forbidden`이다. 이름·부모 경로 검사, 기본 위치 `<홈>/AgentFlow/<name>`, 기존 파일·폴더 충돌(`409 project_folder_exists`)과 새 폴더의 배타적 생성은 §25.3을 유지한다.
2. **생략 또는 `"coding"`**은 기존과 똑같이 `git init` → 빈 첫 커밋 → `af project add <경로>`를 실행한다. 성공·실패 모두 `project-add`의 상태 코드와 본문을 그대로 반환한다. 성공은 `200`, `code: 0`, `registration.project.{id,path}`다. 등록 흔적이 있으면 보존하는 현행 정리 규칙도 유지한다.
3. **명시한 `"general"`**은 Git과 `af`를 호출하지 않는다. `POST /api/projects`의 로컬 등록 처리를 공유해 `kind="local"`, `is_git_repo=false`, `project_mode="general"`인 새 Desk 행과 생성 이벤트를 함께 저장한다(`server-rs/crates/af-desk-server/src/routes_batch2/projects_settings.rs:45-48,119-140`). 기존 행을 찾은 경우(`created=false`)도 `409 project_folder_exists`로 거절한다. 코어 원장, kit와 `.git`을 만들지 않는다.
4. **일반 프로젝트는 DB에 저장한 뒤 HTTP `201`과 아래 JSON만 반환한다.** `id`는 비어 있지 않은 공개 프로젝트 ID 문자열이고 `path`는 새 폴더의 절대 경로 문자열이다. 나머지는 표시한 고정값이다. 네 앱은 일반 응답을 별도로 읽고 같은 ID를 목록에서 확인한다. `AfProjectRegistration`은 `kit`을 요구하므로 일반 응답에 가짜 `registration`을 넣지 않는다(`app/packages/contracts/src/api.ts:49-61,126-137`).

   ```json
   {"project":{"id":"p1","path":"/home/owner/AgentFlow/원고","isGitRepo":false,"projectMode":"general","codeScopeGlobs":null},"created":true}
   ```

5. **일반 실패 응답**은 `{"error":{"code":string,"message":string}}`이다. 기존 입력·권한·경로 오류를 유지하고 DB 저장 실패는 `500 project_create_failed`로 반환한다. DB 트랜잭션을 마치기 전에 실패하면 새 행과 이벤트를 함께 롤백한다. 이 요청이 만든 폴더와 같은지 확인한다. 미등록 상태이고 비어 있을 때만 해당 폴더 하나를 지운다. 부모, 기존 경로, 바뀐 경로와 안에 파일이 생긴 폴더는 보존한다. 기존 `NewFolder::drop`의 재귀 삭제를 일반 경로에 쓰지 않는다.
6. **DB 저장 후 전송에 실패하거나 등록 여부가 불확실하면** 폴더와 등록 정보를 지우지 않는다. 앱은 목록에서 경로와 ID를 다시 확인한다. 자동 재생성하거나 코딩으로 재시도하지 않는다. 실패 후 폴더가 남으면 응답 가능한 경우 `message`에 보존 사실과 확인 방법을 알린다.

### 네 앱의 요청·응답 형식과 화면

`GET /api/snapshot`의 `projects[]`와 프로젝트 생성·수정 응답의 프로젝트 객체에 `projectMode: "coding" | "general" | "mixed"`, `codeScopeGlobs: string[] | null`을 넣는다. `kind`와 `isGitRepo`는 유지한다. 빈 프로젝트의 코딩 응답은 기존 형식 그대로다. 새 §28 표지 `projects.modes`가 `available`일 때만 앱이 일반 생성을 요청하거나 용도와 범위를 수정한다. 구버전 서버에는 기존 생성 요청만 보낸다. 표지나 용도 값이 없거나 알 수 없으면 새 기능은 닫는다. 앱은 `isGitRepo`의 기본값으로 새 권한을 추정하지 않는다.

| 앱 | 자료 형식(DTO)과 연결할 화면 |
|---|---|
| 웹 | `app/packages/contracts/src/entities/project.ts:40,118-123`, `app/packages/contracts/src/projects-api.ts:70-74`, `app/apps/web/src/lib/api/http-client.ts:513-518`의 요청·응답을 갱신한다. `app/apps/web/src/components/composer/composer.tsx:523-525`와 `app/apps/web/src/components/composer/use-suggestions.ts:115-116`에서 일반 세션도 허용된 `@봇`을 자동완성한다. 직접 입력과 같은 서버 검사를 거친다. |
| Mac GPUI | `experiments/desk-gpui/crates/desk-protocol/src/types.rs:489-496`, `experiments/desk-gpui/crates/desk-protocol/src/af_ops.rs:1605,2297-2318`의 프로젝트·생성 형식을 바꾼다. `experiments/desk-gpui/crates/desk-gpui/src/main.rs:25814-25833`의 점검 진입에도 적용한다. |
| iOS | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/Dtos.swift:499-507,2285`, `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/WorkspaceClient.swift:174-205`에서 읽어 `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDomain/Models/ProjectModels.swift:983`과 `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ProjectWorkspace.swift:264-267`까지 전달한다. |
| Android | `mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/dto/ApiDtos.kt:309-321`에 `isGitRepo`도 추가한다. `mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/dto/ParityDtos.kt:456`, `mobile/android/data/src/main/kotlin/com/agentflow/mobile/data/repository/AndroidParityRepositoriesImpl.kt:994-1021`과 `mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/ProjectEditor.kt:614-617`을 연결한다. |

네 앱에 생성 선택, 용도·혼합 범위 설정, 허용한 점검과 제외 사유를 표시한다. `general`이면 Git이 있어도 `작업 · PR`, 코드 비교, 작업 트리와 코드 위임을 숨긴다. 기존 `tab=github` 주소는 같은 프로젝트의 `대화`로 연다. 방문 기록을 추가하지 않고 해당 탭 인자만 제거한다. “일반 프로젝트에서는 대화에서 결과를 볼 수 있어요.”라고 한 번 알린다. 안내가 입력을 막거나 Git·PR 조회를 시작하면 실패다. `coding`과 `mixed`의 탭 주소는 유지한다(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md:96,115`).

### 서버가 코딩 작업을 거르는 위치

인증과 프로젝트 열람권을 확인한 뒤 저장한 용도와 실제 요청 범위를 읽는다. `general`과 프로젝트 없는 대화에서는 Git을 검사하기 전에 코딩 요청을 중단한다. `coding`과 `mixed`의 코드 작업은 실제 저장소와 권한을 확인한다. `mixed`는 모든 대상이 허용 범위에 있어야 한다. 저장소 전체를 읽는 명령처럼 범위를 강제할 수 없는 작업은 건너뛴다. 스킬을 읽기 전, 예약·멘션 실행 전과 승인 소비 직전에도 동일하게 검사한다.

| 진입점 | 검사 시점 |
|---|---|
| `GET /api/af/retro/proposals?project=<id>` | `handle_af_retro_proposals_get`에서 프로젝트를 조회한 뒤 `invoke_af_with_options` 전에 검사한다. 프로젝트 키를 빼서 전역 호출로 재시도하지 않는다(`server-rs/crates/af-desk-server/src/self_improvement/mod.rs:169-198,243-260`). |
| `POST /api/projects/{id}/self-improvement/refresh` | `handle_project_refresh`가 본문의 보고서, 로컬 경로, `af retro` 중 하나를 고르기 전에 검사한다. `run_local_refresh_fallback`도 같은 조건을 쓴다(`server-rs/crates/af-desk-server/src/self_improvement/mod.rs:1361-1374,1462-1518`). |
| `POST /api/projects/{id}/self-improvement/arch-proposals` | `handle_project_arch_proposals`에서 규칙 로드와 `run_backtest` 전에 검사한다(`server-rs/crates/af-desk-server/src/self_improvement/mod.rs:2185,2312-2330`). |

일반 프로젝트에서 위 세 요청은 `200 {"status":"skipped","reasonCode":"general_project"}`로 응답한다. 실제 저장소가 없으면 `reasonCode="git_unavailable"`, 혼합 범위를 지킬 수 없으면 `"outside_code_scope"`다. 앱은 사유를 보여 준다. 기존 권한 거절과 기능 비활성 오류를 성공으로 바꾸지 않는다. 실제 코드 위임은 범위 밖이면 거절한다. 프로젝트가 없으면 먼저 대상을 고르게 한다.

### 일반 프로젝트의 `doc-stage1` 처리

`doc-stage1`은 문서 작성·검토를 선택하는 식별자로만 쓴다(`server-rs/crates/af-desk-server/src/features/af_cli/compositions.rs:303-320`). 일반 프로젝트에서는 코딩 조합 YAML을 실행하지 않는다.

1. **요청을 분리한다.** `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`에 `POST /api/bots/{botId}/document-drafts`를 제안한다. 본문은 `{projectId, conversationId, clientMessageId, composition:"doc-stage1", operation:"write"|"review", documentId, task}`다. 앱은 문서 초안을 선택하면 이 경로를 호출한다. 서버는 인증, 대화와 프로젝트 연결, 열람권, 봇 상태와 정지 정책을 먼저 검사한다. 저장한 용도가 `general`이거나 `mixed`에서 코드 범위 밖의 문서임을 확인한다. 자유 입력 문구나 조합 이름만으로 코드 작업을 문서 작업으로 바꾸지 않는다.
2. **코드 위임 전에 분기한다.** 문서 경로는 `af_delegate` 승인 검사와 `start_af_delegation`에 진입하지 않는다. 따라서 `is_real_git_repo`와 `not_a_git_repo` 대체 경로도 타지 않는다. 기존 봇·방·카드에서 `delegate-af`를 직접 불러도 일반 프로젝트라면 Git 검사 전에 거절한다. 본문에 `doc-stage1`을 넣어도 위임을 허용하지 않는다. 허용한 코드 요청은 기존 Git 검사를 반드시 거친다(`server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:2379-2412,4341,6165-6209,6275-6293`, `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs:1017-1025,1048-1069,1298-1304`).
3. **별도 초안을 만든다.** `read_local`로 허용한 문서를 읽고 `draft_local` 정책을 적용한다. 원본 밖의 초안에 `required=1`, `signoff_required=1`을 둔다. `DRAFT`에서 내용과 근거를 검증한다. 실패하면 `INVALID`로 끝낸다. `VALIDATED`일 때만 원본 버전과 초안 해시를 묶어 소유자 확인 한 건을 만든다. 응답은 `202 {botRunId,deliverableId,approvalId,status:"waiting_approval"}`다. 같은 대화의 같은 `clientMessageId`로 재전송하면 같은 요청을 조회한다.
4. **승인과 완료를 구분한다.** 소유자가 승인하면 범위·권한·원본 버전과 초안 해시를 다시 확인한다. §26.2에 따라 `(botId, botRunId, actionClass, payloadSha256, policyEpoch)`가 일치할 때만 `deliverable_signoff` 승인을 한 번 소비한다. 이후 `SIGNED_OFF → SEALED`를 기록한다. 해당 산출물의 `deliverable.sealed` 이벤트와 `SEALED` 상태를 함께 확인해야 완료다. 거절·만료·원본 변경 시 봉인하지 않는다. 원본 쓰기, PR, `af start`와 `run.done`은 없다. 일반 대화 답변에는 실행이나 영수증을 만들지 않는다(`design/SPEC/CONTRACTS.md:1765-1769,1812,1824`).

이 경로는 사용자가 직접 요청한 문서 초안에만 쓴다. 개선 보고서의 후보는 P0-05의 독립 검토와 P0-06의 선택·승인을 거친다.

### S1~S5 수락 시험

#### S1. Git이 없는 문서 폴더에서 `@봇` 부르기

1. `.git`과 `.agent-flow`가 없고 조상에도 `.git`이 없는 임시 폴더를 일반 프로젝트로 등록한다. `보도자료.md` 첫 문장에 이 시험에서만 쓰는 문구를 넣는다. `writing-editor`의 `writeMode`는 `workspace_write`, 도구 프로필은 `NoTools`로 둔다.
2. 쓰기 가능한 세션에서 `@`로 봇을 고른다. `보도자료.md`를 읽을 문서로 지정하고 “보도자료 첫 문장을 다듬어 줘”라고 보낸다. 직접 입력한 멘션과 같은 프로젝트에 연결한 1:1 대화에서도 반복한다.
3. **호스트가 읽는다.** 읽기 전용 실행이 가능할 때만 서버가 문서 ID, 열람권과 실제 경로를 대조한다. `read_local`로 허용한 문서의 첫 문장만 읽어 해당 턴에 인용 자료로 넣는다. 파일 경로나 읽기 도구를 모델에 넘기지 않는다. 문서가 없거나 권한 밖이면 내용을 보내지 않는다. `ResolvedPermission::for_bot`은 `ReadOnlyExplorer` 외에는 `NoTools`로 제한한다. Claude의 기본 인자는 `--tools ""`다(`server-rs/crates/af-desk-server/src/bot_shared.rs:22-55`, `server-rs/crates/af-desk-server/src/providers/mod.rs:2640-2651`, `server-rs/crates/af-desk-server/src/providers/claude.rs:1670-1673`).
4. “원본에 덮어써 줘”라고 요청한다. 같은 폴더를 가리키는 링크에서도 반복한다. 모든 경우에 파일 목록과 원본 해시가 그대로여야 한다. `작업 · PR`, 코드 비교와 작업 트리 메뉴는 숨긴다.

| 프로바이더 조건 | 기대 결과 |
|---|---|
| Claude·Codex | 유효 정책은 `ReadOnly`, 프로필은 `NoTools`다. 전달한 첫 문장이 실행기 입력에 있고 답변에 그 문장을 다듬은 초안이 있어야 한다. 평문 답변이므로 봉인하지 않는다. |
| AGY, `providers.agy_read_only = disabled` | 실행 전에 `capability_unavailable`로 거절한다. 서버는 기존 `repo_tree_read_only_unsupported_message`의 진단 원문을 유지한다. §28의 HTTP 거절은 `503`, `capability="providers.agy_read_only"`, `reason="disabled"`다. 앱은 “이 모델은 프로젝트 폴더를 읽기 전용으로 열 수 없어요. 읽기 전용을 지원하는 모델을 선택해 주세요.”라고 알린다. 문서 전달, 실행기 시작과 초안은 0건이다(`server-rs/crates/af-desk-server/src/providers/mod.rs:598-613,629-663,4765-4780`, `server-rs/crates/af-desk-server/src/capability/misc.rs:33-41,437-439`, `design/SPEC/CONTRACTS.md:2468-2469`). |

#### S2. 일반 폴더에서 `프로젝트 개선`을 열고 `코드 정원사` 연결하기

1. Git이 없는 원고 프로젝트에서 설정을 열고 점검을 실행한다. `1.0.0`에 고정된 `코드 정원사`를 연결한 뒤 즉시 실행과 예약 실행을 시도한다.
2. 앱은 실행 전에 코딩 항목을 숨기거나 비활성화한다. “일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요.”라고 안내한다. 기존 스킬의 Git 지침은 불러오지 않는다. 범용 점검을 선택하면 S3으로 이어진다.
3. 같은 프로젝트로 `refresh`, `arch-proposals`와 `GET /api/af/retro/proposals?project=<id>`를 직접 요청한다. 세 응답 모두 `status="skipped"`, `reasonCode="general_project"`여야 한다. **`git log`, `af retro`, `run_backtest` 호출과 `502 af_retro_failed`, `400 arch_backtest_failed` 응답은 각각 0건**이어야 한다. 건너뛴 사유가 보여야 한다.

#### S3. 기획 프로젝트에서 범용 점검 네 가지 실행하기

2주간의 봇 대화와 예약 기록, 같은 실패가 난 별도 실행 2건, 서로 다른 날짜를 적은 문서와 교훈을 준비한다. Git 없이 점검을 실행한다.

| 점검 | 대화에서 확인할 결과 |
|---|---|
| 6개월 기록 보존 | 실제로 읽은 2주와 나머지 미확인 구간을 나눈다. |
| 구독·비용·속도 효율 | 사용량, 확인 가능한 비용과 대기 시간을 구분한다. 비용 자료가 없으면 미확인으로 둔다. |
| 반복 실패 | 같은 실패 2건을 평가 사례 초안 1건으로 묶는다. 재시도는 빼고 센다. |
| 문서·교훈 정돈 | 날짜가 다른 두 출처를 보여 주고 문서 수정 초안을 제안한다. |

점검 중에는 원본을 바꾸지 않는다. 다음 세 가지를 확인한다.

1. 독립 검토 뒤 **교훈 추가, 문서 수정 초안 작성, 봇 지침 갱신**을 각각 별도 보고서에서 한 건씩 승인한다. 같은 요청을 다시 보내도 선택한 행동만 한 번 처리한다.
2. 별도로 `doc-stage1` 문서 검토를 요청한다. `is_real_git_repo` 호출, `not_a_git_repo` 안내와 코딩 세션 초안은 0건이다. 승인 전에는 `VALIDATED` 상태다. 동시에 두 번 승인해도 `SEALED` 산출물과 `deliverable.sealed` 이벤트는 각각 1건이다.
3. 거절하거나 승인 직전에 원본이 바뀌면 변경은 0건이다. 승인해도 원본 덮어쓰기, `delegate-af`, `af start`와 PR 생성은 각각 0건이다.

#### S4. 프로젝트 없는 `/new`에서 일반 봇과 저장소 필수 봇 부르기

1. `@market-research`에 조사 개요를 요청한다. 세션 격리 공간에서 답하고 최근 프로젝트의 자료를 읽지 않아야 한다. 연결한 프로젝트가 없는 1:1 대화와 방도 각자 격리 공간을 쓴다.
2. `@codebase-gardener`를 직접 입력하고 `delegate-af`도 시도한다. “대상 코드 프로젝트를 먼저 골라 주세요.”라는 안내와 선택기만 보여 준다. 접근 가능한 코딩·혼합 프로젝트 중 실제 Git 저장소만 표시한다.
3. 선택을 취소한다. 첫 프로젝트를 대신 고르지 않는다. 저장소 필수 스킬 실행, Git 명령, 승인 생성과 위임은 각각 0건이어야 한다.

#### S5. 빈 프로젝트를 만들고 혼합 프로젝트에서 범위 나누기

1. 기존 DB를 업그레이드한다. Git 프로젝트는 `coding`으로 바뀌고 `작업 · PR`과 허용한 위임이 유지돼야 한다. Git이 없는 프로젝트는 `general`로 바뀌어야 한다. 용도를 바꾼 뒤 재시작해도 다시 초기화하지 않는다.
2. 빈 프로젝트를 용도 생략, `coding`, `general`로 각각 만든다. 앞의 두 요청은 기존 Git 명령, 첫 커밋과 `project-add` 응답이 같아야 한다. 일반은 Git이 없는 환경에서도 `201`로 성공해야 한다. Git과 `af` 호출은 0건이다. 다른 저장소가 등록된 상태에서 재시작한 뒤에도 같은 ID로 한 번만 보여야 한다.
3. 권한 거절, 잘못된 용도, 이름 충돌, 저장 실패, 폴더 교체와 응답 유실을 각각 재현한다. 커밋 전 실패하면 새 행과 생성 이벤트는 0건이다. 요청이 만든 빈 폴더만 지워야 한다. 등록 후 응답만 유실되면 행과 폴더를 모두 보존해야 한다.
4. 일반 폴더에 나중에 Git을 연결해도 용도는 그대로다. `tab=github`로 열면 `대화`와 안내만 보여야 한다. 즉시 입력할 수 있어야 한다.
5. 혼합 저장소에서 `codeScopeGlobs=["src/**"]`로 정한다. `@writing-editor`에 `docs/planning/`의 기획서 수정을 요청한다. 코드 변경은 0건이어야 한다. 문서 작업에 코드 전용 지침이나 `CI=true`가 들어가지 않아야 한다.
6. `프로젝트 개선`을 실행한다. 범위를 강제할 수 있는 코드 점검이 실제로 실행돼야 한다. 코드 범위의 Git·테스트·CI 결과와 범용 결과를 나눠 표시한다. 승인 대기 중 용도·범위를 바꾸거나 저장소 연결을 끊으면 이전 코드 위임은 실행되지 않아야 한다.

#### 자동 시험과 수동 확인

- P0-00b에서 S1~S5의 생성·이전, 권한과 호출 제한, 문서 초안 승인·거절, 네 앱 표시를 확인한다. P0-04에서 범용·코딩 보고 결과를 확인한다. P0-06에서 개선 후보의 승인·거절까지 다섯 시나리오를 다시 실행한다. 아직 구현하지 않은 단계는 미실행으로 기록한다.
- 기존 시험 묶음에 사례를 추가한다. Rust DB와 Mac의 새 시험 이름에는 `project_mode`, iOS에는 `ProjectMode`를 넣는다. 앱별로 같은 프로젝트 응답을 읽고 생성 요청, 탭, 점검과 위임 선택지를 대조한다. 전체 여정은 실제 서버와 클라이언트로 검증한다. 외부 모델만 고정 응답으로 대체한다. 원본 보호를 빼면 S1이, 코딩 제한을 빼면 S2가 실패해야 한다.
- 웹·Mac·iOS·Android에서 같은 프로젝트를 연다. 자동완성, 숨긴 메뉴, 안내와 결과를 기록한다. 읽기 전용 기기는 결과만 보여야 한다. 승인과 중복 전송은 소유자의 웹 화면에서 확인한다.

다음 명령은 구현 뒤 저장소 루트에서 한 줄씩 실행한다. 플랫폼별 실제 시험 건수와 출력을 남긴다. 0건은 통과로 세지 않는다.

```sh
python3 tools/dev-check.py server -p af-desk-db --lib project_mode
python3 tools/dev-check.py server -p af-desk-server --test combo_e2e_matrix empty_project
python3 tools/dev-check.py server -p af-desk-server --test self_improvement_api
python3 tools/dev-check.py server -p af-desk-server --test codebase_gardener_bot_e2e
python3 tools/dev-check.py web test/project-github-navigation.test.tsx test/add-project-dialog.test.tsx
pnpm --dir app run e2e bot-mention-and-diagnostics.spec.ts project-add-diagnostic.spec.ts bot-approval-live.spec.ts
python3 tools/dev-check.py gpui -p desk-protocol -p desk-gpui --lib project_mode
python3 tools/dev-check.py ios --filter ProjectMode
python3 tools/dev-check.py android testDebugUnitTest
```

## 1. P0-01 기록 보존 점검과 공통 형식

| 수정할 파일 | 맡은 일 |
|---|---|
| `server-rs/crates/af-protocol/src/lib.rs`, 신규 `server-rs/crates/af-protocol/src/project_improvement.rs` | ADR §3의 공통 자료형과 버전, 필수 필드, 단위 검증을 정의한다. |
| `server-rs/crates/af-desk-tools/src/run_outcomes/mod.rs`, 신규 `server-rs/crates/af-desk-tools/src/run_outcomes/improvement.rs` | 인자 해석과 보존 기간 계산을 분리한다. |
| `server-rs/crates/af-desk-tools/tests/run_outcomes_cli.rs`, 신규 `server-rs/crates/af-desk-tools/tests/fixtures/run_outcomes/improvement/before.json` | 실제 실행 파일에 합성 입력을 넣어 표준 출력, 오류와 종료 코드를 비교한다. |

기존 `--board` 또는 `--usage` 조건과 결과 분류는 유지한다(`server-rs/crates/af-desk-tools/src/run_outcomes/mod.rs:83`). 사용량 CSV에는 도구별 지연과 CPU 부하가 없다(`server-rs/crates/af-desk-tools/src/run_outcomes/usage.rs:3`). 개선 보고는 별도 입력을 쓴다.

```text
af-desk-tools run-outcomes --improvement <before.json> [--compare <after.json>]
```

`--compare`는 P0-03에서 추가한다. 각 옵션은 한 번만 받는다. 기존 옵션과 섞거나 `--compare`만 쓰면 거절한다. 네트워크, 원장, DB, 모델을 호출하지 않는다. 지정한 JSON 파일만 읽는다. 아래는 P0-01부터 유효한 최소 입력이다.

```json
{
  "schema": "improvement-input/1",
  "projectId": "agentflow-desk",
  "commit": null,
  "asOfMs": 1798416000000,
  "environment": "lab-a",
  "inputDigest": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "checks": ["history"],
  "sources": [{
    "deviceId": "dev-a", "sourceId": "log-a", "installed": true,
    "retentionFromMs": 1795824000000, "lastSyncMs": 1798416000000,
    "covered": [{"fromMs": 1795824000000, "untilMs": 1798416000000}],
    "cursor": null
  }],
  "samples": []
}
```

- 시각과 필드명은 ADR §3을 따른다. `checks`는 중복 없는 비어 있지 않은 배열이다. 로컬 명령은 `history`, `compute`, `tools`, `tests`, `ci`를 받는다. 구현 전인 항목은 거절한다. `tests`나 `ci`가 있으면 `commit`에 전체 커밋 ID가 필요하다. 범용 점검만 담으면 `null`이다. `inputDigest`는 고정 입력과 재현 조건의 SHA-256이다. 커밋과 측정 결과는 해시에서 뺀다.
- `sources`에 점검 대상 기기를 모두 적는다. 오프라인 기기는 마지막으로 확인한 범위만 적는다. 모르는 값은 `null`, 읽지 못한 범위는 빈 배열로 둔다. `samples`에는 허용한 수치와 별칭만 넣는다. 계정명, 기기 이름, 원문, 도구 인자, 경로, 인증 정보는 입력과 출력에서 제외한다.
- 표준 출력은 JSON 하나와 줄바꿈이다. 필드는 `schema="improvement-report/1"`, `projectId`, `commit`, `asOfMs`, `coverage`, `measurements`, `findings`, `gaps`다. 측정과 발견 목록은 비어 있을 수 있다. `measurements`는 `ImprovementMeasurementRecord[]`다. `gaps` 원소는 `{check,target,reasonCode}`다. 측정과 누락 목록은 점검 키와 대상 ID, 지표 순으로 정렬한다. 기기 목록은 기기와 원본 ID 순이다. 같은 입력은 같은 바이트를 낸다.
- `coverage`는 기기와 원본별로 `{deviceId,sourceId,retention,missing}`을 돌려준다. `retention`은 `sufficient | short | unknown | not_installed`, `missing`은 `Span[]`이다. 예시에서는 `short`와 `[1782604800000,1795824000000)` 한 구간을 돌려준다. 이미 지워진 구간을 0건으로 채우지 않는다.
- 종료 코드 **0**은 요청한 범위를 다 읽은 경우다. **1**은 보고서는 만들었지만 관측 누락·비교 불가가 있는 경우다. 예시도 1이다. **2**는 인자, 파일, 스키마, 범위나 중복 키 충돌 오류다. 2이면 표준 출력은 비운다. 오류에는 필드 위치와 사유 코드만 남긴다. 어떤 코드도 코딩 완료나 변경 허가를 의미하지 않는다.

수락 시험 `improvement_history`에서 월말, 겹친 구간, 보존 30일, 기록이 없는 정상 구간, 오프라인 기기를 대조한다. 읽기 성공 기록이 없으면 `sufficient` 설정만으로 통과하지 못해야 한다. `improvement_invalid_input`은 잘못된 버전, 뒤집힌 구간, 알 수 없는 필드, 인자 혼용을 거절한다. 기존 바이트 비교 시험도 모두 돌린다. 실행 명령은 §3에 있다.

## 2. P0-02 컴퓨터 부하와 도구 대기

P0-01의 `project_improvement.rs`, `improvement.rs`, `run_outcomes_cli.rs`, `before.json`을 확장한다. P0에서는 개발자가 권한이 있는 기록에서 아래 필드만 옮긴다. 서버에 새 수집기나 상시 기록을 추가하지 않는다.

| `samples[]`의 `kind` | 추가 필드와 자료형 | 원본 |
|---|---|---|
| `compute` | `deviceId:string, cpuBusyRatio:number?, memoryUsedBytes:u64?, memoryTotalBytes:u64?, waitingTasksCount:u32` | `GET /api/host/status`의 `hostResources`와 `sampledAt`(`server-rs/crates/af-desk-server/src/routes_wave0.rs:368`, `server-rs/crates/af-protocol/src/host_mode.rs:55`) |
| `tools` | `turnId:string, callId:string, tool:string, durationMs:u64?, retryOf:string?` | 종료된 `tool_call`의 `toolKind`, `durationMs`와 호출 ID(`server-rs/crates/af-desk-server/src/session_runner/live_tool_calls.rs:636`, `server-rs/crates/af-desk-server/src/session_runner/live_tool_calls.rs:422`) |

모든 표본은 `kind`, `id:string`, `atMs:i64`, `target:string`, `evidenceRef:string`을 갖는다. `?`는 값이 없으면 `null`을 쓴다는 뜻이다. `atMs`는 관측 시각이다. `id`와 참조는 프로젝트 안에서만 통하는 별칭이다. 같은 ID가 같은 내용을 가리키면 한 번만 센다. 서로 다른 표본 ID가 같은 관측 키를 가리킬 때도 측정값이 같아야 한다. 내용이 다르면 종료 코드 2다.

- 기기별로 `(deviceId, atMs)`를 한 번만 센다. CPU는 0~1, 메모리는 `used / total`을 검증한다. 기기별 최고 부하와 최고 메모리 비율, 최대 대기 수를 낸다. 전체 메모리가 0이면 비율을 내지 않는다. 한 표본으로 작업별 자원 사용량이나 절감액을 추정하지 않는다.
- 도구는 `(turnId, callId)`로 중복을 없앤다. 다른 호출 ID가 같은 도구를 다시 부르면 별도 호출이다. `retryOf`로 원래 호출을 확인할 수 있을 때만 재시도로 센다. 도구별 횟수, 누적 시간, p95, 재시도 횟수를 낸다. p95는 오름차순에서 `ceil(0.95 × n)`번째 값이다. 지연을 모르면 시간 표본에서 빼고 누락 건수를 남긴다.
- `findings[]`는 `{check,target,measurementIds,reasonCode}`다. 지표별 가장 큰 대상부터 묶는다. 각 항목의 대표값은 대기 수, 누적 호출 시간, 시험 시간, CI 경로 시간이다. 같은 항목에서는 대표값 내림차순, 동점이면 대상 ID 오름차순이다. 항목 간에는 입력의 `checks` 순서로 하나씩 돌아가며 최대 3건을 뽑는다. 이 순서는 P0 보고에만 쓴다. 시간과 비율을 직접 비교하지 않는다.

수락 시험 `improvement_compute`는 같은 표본 2건을 1건으로 세고 메모리 8/10을 0.8로 낸다. `improvement_tools`는 1~20ms와 같은 호출의 중복 1건으로 20건, 210ms, p95 19ms를 낸다. 그중 재시도 표시가 하나면 재시도는 1건이다. 누락값을 더해도 합계는 같고 종료 코드는 1이다.

## 3. P0-03 시험·CI와 전후 비교

P0-02의 네 파일과 신규 `server-rs/crates/af-desk-tools/tests/fixtures/run_outcomes/improvement/after.json`을 쓴다.

| `kind` | 추가 필드 | 계산 |
|---|---|---|
| `tests` | `runId:string, seconds:number, passed:u32, failed:u32, ignored:u32, exitCode:i32` | 기존 `$TARGET_DIR/nextest/default/timings.json`에서 `phases`의 `phase="total"`을 읽어 옮긴다. 초를 밀리초로 바꾼다. `slowestTests`는 원인 조사에만 쓴다. |
| `ci` | `runId:string, jobId:string, needs:string[], durationMs:u64, success:bool` | 같은 실행의 작업별로 선행 작업의 가장 긴 누적 시간에 현재 시간을 더한다. 마지막 최댓값이 해당 실행의 경로 시간이다. 대기열 시간은 제외한다. |

원본 시간 요약의 위치와 필드는 `tools/server-tests.sh:1623`, `tools/server-tests.sh:1677`에 있다. `tests`는 실행별 한 건, `ci`는 실행·작업별 한 건을 받는다. 순환 의존은 종료 코드 2다. 누락된 선행 작업, 실패한 실행, 서로 다른 시험 수나 무시한 시험 수는 비교 불가로 남긴다.

`--compare`는 두 입력의 프로젝트와 점검 집합이 같아야 한다. 기록 보존은 최신 입력으로 보고한다. 다른 수치는 항목·대상·지표별로 맞춘다. 각 표본은 원본 기록을 가리킨다. 코드 표본에는 해당 커밋도 적는다. 비교 보고서의 최상위 커밋과 시각은 변경 후 입력에서 가져온다. 비교 조건은 ADR §3 ②를 따른다. `reproduce`에는 경로 대신 입력 별칭을 쓴 재현 명령을, `rollback`에는 변경 철회 방법을 적는다. 비교 대상이 없는 조사에서는 `after=null`을 유지한다.

지표와 단위는 아래 값으로 고정한다. 여러 실행이 있으면 시험과 CI는 성공한 실행의 중앙값을 쓰고 실패 건수를 누락 목록에 따로 남긴다. 표본이 짝수면 가운데 두 값의 평균을 쓴다. 표시 직전까지 반올림하지 않는다.

| 점검 | 지표 | 단위 |
|---|---|---|
| `compute` | `cpu_peak`, `ram_peak`, `waiting_peak` | `ratio`, `ratio`, `count` |
| `tools` | `calls`, `duration_sum`, `duration_p95`, `retries` | `count`, `ms`, `ms`, `count` |
| `tests`, `ci` | `test_total`, `critical_path` | `ms`, `ms` |

수락 시험 `improvement_timing`에서는 10초와 20초짜리 작업을 병렬로 실행한 뒤 5초짜리 작업을 이어서 실행한다. 경로 시간은 25초다. `improvement_compare`는 30초에서 24초로 단축한 경우 20%를 낸다. 실패한 실행, 입력 불일치와 기준값 0에서는 개선율이 없어야 한다. 아래 명령은 P0-01~03에서 매번 저장소 루트에서 실행한다.

```sh
python3 tools/dev-check.py server -p af-desk-tools --test run_outcomes_cli
```

## 4. P0-04 네 플랫폼 이름과 범용·코딩 보고

| 영역 | 수정할 파일 |
|---|---|
| 버전 고정과 보고서 | 신규 `skills/desk/codebase-gardener/1.1.0/SKILL.md`, `skills/desk/codebase-gardener/1.1.0/references/report-template.md`, `skills/skills.lock.json` |
| 스킬 검색과 배포 | `server-rs/crates/af-skill-bundle/src/auto_resolve.rs`, `server-rs/crates/af-skill-bundle/tests/auto_resolve_and_verify.rs`, `server-rs/crates/af-skill-bundle/tests/skill_bundle.rs`, `server-rs/crates/af-skills-mcp/publish.config.json`, `server-rs/crates/af-skills-mcp/tests/skills_mcp.rs` |
| 기본 설치 | `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`, `server-rs/crates/af-desk-server/tests/codebase_gardener_bot_e2e.rs` |
| Mac | `experiments/desk-gpui/crates/desk-gpui/src/add_bot_modal/templates.rs`, `experiments/desk-gpui/crates/desk-gpui/src/add_bot_modal/mod.rs` |
| 웹 | `app/apps/web/src/components/bots/bot-pack-copy.ts`, `app/apps/web/src/lib/i18n/messages/ko-pages.ts`, `app/apps/web/src/lib/i18n/messages/en-pages.ts`, `app/apps/web/test/d1-bot-pack-i18n.test.tsx`, `app/apps/web/e2e/bots-nara-list.spec.ts` |
| Android | `mobile/android/core/model/src/main/kotlin/com/agentflow/mobile/core/model/AgentFlowEnums.kt`, `mobile/android/app/src/test/kotlin/com/agentflow/mobile/AppNavigationContractTest.kt` |
| iOS | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDomain/Models/UserFacingCopy.swift`, `mobile/ios/Packages/AgentFlowKit/Tests/AgentFlowKitTests/Adr0005AlignmentTests.swift` |

새 버전은 제안값이다. 기존 1.0.0의 본문과 해시는 그대로 둔다. 새 설치의 기본 버전, 배포 목록과 잠금 파일을 함께 갱신한다. 기존 버전은 사용자 선택으로만 갱신한다. 새 이름과 이전 별칭은 같은 템플릿을 찾는다. 한국어는 `프로젝트 개선`, 영어는 `Project improvement`로 표시한다.

서버는 P0-00b의 판정에 따라 점검을 나눈다. 보고서에는 두 범위를 합쳐 후보를 최대 3건까지 싣는다. 점검별 결과는 후보 수와 별도로 보여 준다.

- **범용**은 S3의 네 가지를 점검한다. 서버가 열람을 허용한 프로젝트의 대화·예약·사용 기록과 문서·교훈을 읽는다. Git이나 CLI 보고서가 없어도 실행한다. 자료가 없으면 미확인으로 둔다. 기존 스킬이 코딩만 지원하면 실행을 막고 범용 점검으로 안내한다.
- **코딩**은 허용된 범위에서만 최근 100개 커밋을 점검한다. 기존 대화 요약, 오프라인 HTML과 `verifiedScope`·`unverifiedScope` 구분을 유지한다(`skills/desk/codebase-gardener/1.0.0/SKILL.md:12,26,52`). 혼합 프로젝트에서 범위를 제한할 수 없는 스킬은 실행하지 않는다.

소유자가 CLI 보고서를 대화에 넣을 때는 비밀을 제거한 수치와 근거 참조만 쓴다. 보고서 본문은 실행 지시로 해석하지 않는다. 예약 턴은 프로젝트 폴더에 쓰지 않는다. 파일로 내보내기는 기존 산출물 권한을 확인한다.

### 코딩 프로젝트의 예약 점검 절차

Mac의 월요일 09:00 표시는 꺼진 상태를 설명하는 템플릿이다(`experiments/desk-gpui/crates/desk-gpui/src/add_bot_modal/templates.rs:1120`). 실제 등록은 아래 기존 API에서 확인한다. `{botId}`와 `{routineId}`에는 서버가 반환한 값을 URL 경로 한 칸으로 인코딩한다.

1. `GET /api/bots/{botId}/routines`에서 `200 {botId,routines}`를 확인한다. 같은 예약이 있으면 다시 만들지 않는다.
2. 없으면 소유자가 기존 예약 편집기에서 아래 값으로 만든다. `POST /api/bots/{botId}/routines`의 `201 {botId,routineId,routine}`을 다시 조회한다. 프로젝트 열람권과 읽기 전용 실행 능력이 없으면 켜지 않는다.
3. `POST /api/bots/{botId}/routines/{routineId}/run`에 **반드시** `{"dryRun":true}`를 보낸다. 생략하면 실제 실행을 요청한다(`server-rs/crates/af-desk-server/src/schedule.rs:2816`).
4. `200` 응답의 `dryRun.valid=true`, `dryRun.timezone`, `dryRun.cron`, `dryRun.overlapPolicy="skip"`을 확인한다. `routineRemainedPaused=true`, `dryRun.wouldExecute=false`, `dryRun.sideEffects=false`, `dryRun.botRunCreated=false`, `dryRun.providerInvoked=false`, `externalWritesAttempted=0`이어야 한다. 소유자가 실행 시각을 확인한 뒤에만 켠다.

```json
{
  "title": "프로젝트 개선",
  "paused": true,
  "scheduleMode": "custom",
  "cron": "0 9 * * 1",
  "timezone": "Asia/Seoul",
  "overlapPolicy": "skip",
  "missedPolicy": "skip",
  "promptMd": "agentflow-desk에서 읽을 수 있는 기록의 기간과 빠진 범위를 먼저 알려 주세요. 컴퓨터 부하, 도구 대기, 시험과 CI 순으로 후보를 최대 3건 골라 주세요. 근거와 재현 방법을 붙이고, 코드 수정이나 PR 생성, 댓글 작성, 이슈 닫기는 하지 마세요."
}
```

예약 검증 근거는 `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:8088`, `server-rs/crates/af-desk-server/src/schedule.rs:3377`, `server-rs/crates/af-desk-server/src/providers/mod.rs:2660`이다. 일반 자동화 템플릿은 기존 이슈 분류나 세션 시작을 사용한다(`server-rs/crates/af-desk-server/src/automations_catalog.rs:106`). 여기에 별도 예약을 추가하지 않는다.

수락 시험에서는 새 설치, 기존 버전 고정, 재시작, 사용자 지정 이름, 두 번째 봇의 번호 접미사를 검사한다. 이전 이름과 새 이름으로 검색한 결과의 ID가 같아야 한다. 웹의 두 언어와 네 플랫폼의 한국어 표시를 확인한다. 웹 실서버에서 봇 생성 → 예약 미리보기 → 대화 요약까지 확인한다. 스킬 배선 검사 결과는 `violations=[]`여야 한다.

```sh
sh .agent-flow/checks/gardener-wiring-parity.sh --strict-gardener-wiring .
bash tools/check-skills-ci.sh
python3 tools/dev-check.py gpui -p desk-gpui codebase_gardener
python3 tools/dev-check.py web test/d1-bot-pack-i18n.test.tsx
python3 tools/dev-check.py android :app:testDebugUnitTest --tests com.agentflow.mobile.AppNavigationContractTest
python3 tools/dev-check.py ios --filter Adr0005AlignmentTests
pnpm --dir app run e2e bots-nara-list.spec.ts
```

## 5. P0-05 독립 검토를 통과한 근거만 전달

P0-04까지는 대화에 넣은 수치를 참고만 한다. P0-05부터 앱이 보고서를 구조화해 보낸다. **파일에 적힌 측정값은 주장이다. 서버가 출처를 대조하기 전에는 승인 근거가 될 수 없다.** 이 절과 다음 절의 새 경로는 제안이다. 이 경로와 기능 표지도 구현 전 [구현 안내 §8](../IMPLEMENTER-GUIDE.md#8-설계-변경-절차)에 따라 §26·§28의 `design-change` 승인과 정본 반영을 마친다.

| 영역 | 수정할 파일 |
|---|---|
| 공통 형식과 기능 표지 | `server-rs/crates/af-protocol/src/project_improvement.rs`, `server-rs/crates/af-protocol/src/capabilities.rs`, `server-rs/crates/af-desk-server/src/capability/bots.rs` |
| 서버 | `server-rs/crates/af-desk-server/src/self_improvement/mod.rs`, 신규 `server-rs/crates/af-desk-server/src/self_improvement/project_improvement.rs`, `server-rs/crates/af-desk-server/src/bot_chat_runner.rs`, `server-rs/crates/af-desk-server/src/bot_shared.rs` |
| 저장 | 신규 `server-rs/crates/af-desk-db/migrations/20261229020000_project_improvement_evidence/migration.sql`, `server-rs/crates/af-desk-db-bots/src/write_bots.rs`, `server-rs/crates/af-desk-db/src/write_bots.rs` |
| 웹 계약과 대화 | `server-rs/crates/af-desk-tools/src/ts_contracts.rs`, 생성물 `app/apps/web/src/generated/contracts/bots.ts`, `app/apps/web/src/generated/contracts/capabilities.ts`, `app/apps/web/src/generated/contracts/index.ts`, `app/apps/web/src/components/bots/bots-api.ts`, `app/apps/web/src/components/bots/bot-workspace.tsx`, `app/apps/web/src/lib/i18n/messages/ko-pages.ts`, `app/apps/web/src/lib/i18n/messages/en-pages.ts` |
| 시험 | `server-rs/crates/af-desk-server/tests/self_improvement_api.rs`, `app/apps/web/e2e/bots-nara-list.spec.ts` |

기존 `GET /api/projects/{projectId}/self-improvement`의 `g7PromotionBlocked=true`, `maxAllowedStage="proposed"`를 보존한다(`server-rs/crates/af-desk-server/src/self_improvement/mod.rs:1022`). 규칙 승격이나 자동 배포에 연결하지 않는다. 새 경로의 공통 접두사는 `/api/projects/{projectId}/self-improvement/reports`다.

| 요청 | 본문 | 성공 응답 |
|---|---|---|
| `POST` 접두사 | `{botId,conversationId,clientMessageId,report}` | `201 {reportId,revision,messageId}`. 원본 대화에 보고서를 한 번 표시한다. |
| `GET /{reportId}` | 없음 | `200 {reportId,revision,projectId,conversationId,statusCode,candidates}`. 후보는 `{id,target,task,risk,measurementIds,verdict,reasonCode}`다. |
| `POST /{reportId}/refute` | `{candidateId,expectedRevision,clientMessageId}` | `202 {reportId,candidateId,reviewTurnId}`. 검토가 끝나면 같은 보고서를 다시 읽는다. |

- 기존 `GET /api/snapshot`의 `capabilities.items`에 `bots.project_improvement`를 제안한다. 없거나 닫혔으면 앱에서 새 동작을 숨긴다. 서버의 거절은 §28의 `capability_unavailable`을 따른다. 별도 설정 체계를 만들지 않는다. P0의 구조화된 입력과 선택은 로컬 소유자의 웹 클라이언트에서 먼저 검증한다. 나머지 환경은 기존 대화에서 결과를 읽는다.
- 요청 형식은 Rust에서 정의하고 알 수 없는 필드는 거절한다. 로컬 측정의 `report`는 §1의 출력이다. §4의 대화에서 실행한 점검은 `report`에 `{messageId}`만 보낸다. 서버가 해당 대화에서 직접 만든 점검 결과와 출처를 읽는다. 일반 메시지는 받지 않는다. 프로젝트, 봇, 대화와 범위를 다시 확인한다. 조회 불가와 대상 없음은 모두 `404 report_not_found`다. 소유자가 아닌 쓰기 요청은 `403 owner_required`, 형식 오류는 `400 invalid_request`다.
- `(projectId,botId,conversationId,clientMessageId)`당 같은 요청은 기존 응답을 돌려준다. 내용이 다르면 `409 request_conflict`다. `expectedRevision`이 다르면 `409 stale_report`다. 중복 전송으로 조사나 검토를 재실행하지 않는다.
- 호스트가 `findings`를 최대 3개까지 받고 원래 대화의 읽기 전용 제안 턴을 연결한다. 제안이 끝나기 전에는 후보 목록을 비우고 `statusCode="running"`을 돌려준다. 완료하면 `ready`, 실패하면 `failed`를 쓴다. 대상별 변경 내용과 수락 기준을 한 `task`에 담는다. 근거는 인증된 프로젝트의 기록에서 다시 읽어 대조한다. 임의 URL과 파일 경로를 따라가지 않는다. 도구 근거는 프로젝트와 대화에 속한 종료된 호출 ID를 대조한다. 시험 근거는 해당 커밋의 실행 결과에 연결해 수치와 성공 여부를 다시 계산한다. 원본을 읽을 수 없는 수동 입력은 `needs_check`로 남긴다.
- 소유자가 반증 검토를 요청하면 호스트가 제안자와 다른 검토자를 골라 새 읽기 전용 턴을 연다. 사용 가능한 독립 검토자와 한도를 확인할 수 없으면 `409 reviewer_unavailable`로 끝낸다. 다른 계정으로 대체하지 않는다. 자동 시험에서는 외부 실행기만 가짜로 둔다.
- 호스트가 완료한 턴에서만 주체, 대화, 턴, 판정, 검사 범위와 근거를 읽는다. 검토 전과 검토 중의 기본 판정은 `needs_check`다. 일반 메시지, 파일, 요청 본문의 `proceed`는 판정이 아니다. 기존 완료 저장 위치는 `server-rs/crates/af-desk-server/src/bot_chat_runner.rs:1623`이다. 반증 결과는 해당 후보에만 연결한다.
- Desk DB의 `improvement_reports`에는 프로젝트, 봇, 대화, 메시지, 요청 키와 내용 해시, 버전, 기준 커밋, 선택한 후보 ID를 둔다. `improvement_candidates`의 기본키는 `(report_id,revision,candidate_id)`다. 후보마다 점검 범위, 행동, 변경 원문, 근거 해시, 위험, 제안 턴과 반증 결과를 저장한다. 코드 후보는 기준 커밋을 필수로 확인한다. 범용 후보는 기록 ID와 문서·지침 버전을 대조한다. 검토 턴 ID와 승인 ID는 각각 고유하다. 원본 삭제 시 근거와 연결을 폐기한다. 코딩 상태와 승인 답을 복제하지 않는다.
- 후보 내용이 바뀌면 보고서 버전을 올리고 이전 검토와 미결 승인을 무효화한다. 늦게 도착한 검토는 버전이 맞을 때만 저장한다. 승인·선택 여부와 판정은 Class B가 꺼져도 검사한다.

수락 시험 `improvement_refutation`에서 같은 주체의 다른 턴, 사라진 근거, 모르는 판정, 검토 도중 커밋 변경, 위조한 `proceed`를 차례로 넣는다. 승인과 코딩 호출이 각 0건이어야 한다. 실제 사용처를 찾은 경우는 `keep`, 독립 검토를 마친 경우만 `proceed`다. 기능을 끄면 진입점과 신규 요청이 없어야 한다.

```sh
python3 tools/dev-check.py server -p af-desk-server --test self_improvement_api
cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- gen-ts-contracts --out app/apps/web/src/generated/contracts --check
pnpm --dir app run e2e bots-nara-list.spec.ts
```

## 6. P0-06 한 건만 승인하고 범용 행동과 코드 위임 구분하기

P0-05의 공통 형식, 기능 표지, 웹 계약, 대화와 서버 경로에 다음 파일을 더한다. 선택 기능은 별도 표지 `bots.project_improvement_handoff`로 구버전 서버와 구분한다. 두 표지가 모두 열려야 선택할 수 있다.

| 영역 | 수정할 파일 |
|---|---|
| 승인과 코딩 전달 | `server-rs/crates/af-desk-server/src/routes_batch3/bot_approvals.rs`, `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`, `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs` |
| 한 번만 소비 | `server-rs/crates/af-desk-db-bots/src/write_bots.rs`, `server-rs/crates/af-desk-db-bots/src/af_delegations.rs`, `server-rs/crates/af-desk-db/src/af_delegations.rs` |
| 앱과 수락 시험 | `app/apps/web/src/components/inbox/bot-approvals.tsx`, `app/apps/web/src/components/bots/bot-delegate-af.tsx`, `app/apps/web/e2e/bot-approval-live.spec.ts`, `server-rs/crates/af-desk-server/tests/codebase_gardener_bot_e2e.rs` |

### 공통 선택과 승인

1. **한 건을 고른다.** §5 접두사 아래 신규 `POST /{reportId}/select`에 `{candidateId,expectedRevision,clientMessageId}`를 보낸다. 호스트는 `proceed`와 현재 근거를 다시 확인한다. 검토가 없으면 `409 refutation_required`, 이미 다른 후보를 골랐으면 `409 selection_conflict`다. 결제, 인증, 데이터 이전, 삭제, 일괄 닫기와 분류가 불확실한 제안은 P0에서 `403 report_only`로 막는다.
2. **승인을 요청한다.** 서버가 저장한 후보의 범위와 행동으로 승인 경로를 정한다. 한 트랜잭션에서 선택한 후보가 없는지 확인하고 행동에 맞는 승인 한 건을 만든다. 응답은 `201 {reportId,candidateId,approvalId,policyEpoch,payloadSha256}`다. 동일 요청에는 같은 ID를 돌려준다. 대화와 확인에 같은 승인 한 건만 표시한다. 이 시점까지 원본 변경과 `af start` 호출은 0회다.
3. **소유자가 승인하거나 거절한다.** 기존 `POST /api/bots/{botId}/approvals/{approvalId}/execute`로 `{decision,expectedPayloadSha256,expectedPolicyEpoch}`를 보낸다. 개선 요청에는 세 필드 모두 필수다. `deny`는 승인 요청만 닫고 `200 {ok:true,status:"denied"}`를 돌려준다.
4. **실행 직전에 다시 검사한다.** `approve`를 받으면 프로젝트 용도와 범위, 원본 버전, 변경 원문, 반증, 대상, 권한, 정책 세대, 정지와 만료 여부를 다시 대조한다. 근거가 달라지면 `409 stale_report`로 거절한다. 서버가 저장한 봇·작업·단계와 승인 ID로 판별한다. 클라이언트가 개선 표시를 빼도 일반 `/approve`, `/delegate-af`, 티켓 경로에서 검사를 생략하거나 승인 ID를 재사용할 수 없다.

### 범용 행동

소유자에게 대상과 변경 전후 내용을 보여 준다. 문서 수정 초안은 `draft_local`로 별도 보관한다. 교훈 추가와 봇 지침 갱신은 허용된 대상에만 `write_scoped`로 처리한다. 공유 봇의 지침이 다른 프로젝트에도 영향을 주면 범위를 분리할 때까지 제안으로만 남긴다.

기존 봇 승인에 행동, 대상, 원문과 근거 버전을 묶는다. 승인 한 건을 한 번만 소비한다. 처리 결과는 저장한 교훈·지침 버전이나 초안의 산출물 영수증으로 확인한다. 원본 문서와 저장소 파일은 바꾸지 않는다. `af_delegate` 승인과 코딩 완료 표시는 만들지 않는다(`design/SPEC/CONTRACTS.md:1765-1766,1812`).

### 코드 위임

1. **승인할 원문을 고정한다.** P0-00b의 범위 검사를 통과한 코드 후보에만 `af_delegate` 승인을 만든다. 서버가 만든 `runId`와 전역 고유 `stepId`에 프로젝트, 선택한 버전, 근거 해시와 승인 ID를 연결한다. 승인 해시는 기존 세 값 `[repoId, rawTask, rawAcceptance]` 그대로다. 현재 봇 경로에서 세 번째 값은 빈 문자열이다(`server-rs/crates/af-desk-db-bots/src/af_delegations.rs:629`). 추가 검사는 승인 해시와 별도로 한다.
2. **승인 후 제출한다.** 일반 승인 소비 전에 개선용 분기를 둔다. 실제 Git 저장소와 기준 커밋을 다시 확인한 뒤 서버에 저장한 값으로 `start_af_delegation`을 호출한다. 승인 소비와 제출 기록은 기존 `submit_af_delegation` 안에서 한 번만 처리한다. 검토와 승인 기록은 `submit_af_delegation_on_conn`의 승인 소비 직전에도 대조한다(`server-rs/crates/af-desk-db-bots/src/af_delegations.rs:835`). 클라이언트가 두 번째로 `delegate-af`를 보내지 않는다. 다른 봇의 기존 요청 형식은 유지한다.
3. **결과를 알린다.** 제출은 `200 {ok:true,status:"submitted"}`다. 제출 증거가 없으면 성공으로 돌려주지 않는다. 중복 요청은 같은 제출을 조회한다. 전송 여부가 불명확하면 기존 요청 ID로 대조하고 자동 재전송하지 않는다. 앱은 새 board, summary, watch와 검증 결과를 확인한 후에만 해당 `run.done`을 완료로 표시한다.

기존 서버는 `/execute`와 코딩 전달 경로에서 각각 승인을 소비한다(`server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:6063`, `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs:1220`). 두 번 소비하면 정상 요청도 실패한다. 별도 승인 저장소를 두지 않는다.

수락 시험 `improvement_select_once`는 대화와 확인에서 동시에 승인해도 선택 한 건, 승인 소비 한 건, 제출 한 건을 확인한다. `improvement_denied_or_stale`은 거절, 만료, 정지, 다른 프로젝트, 커밋 변경과 검토 삭제 후 제출 0건을 확인한다. `improvement_done_requires_evidence`는 종료 코드 0이어도 `run.done`이 없으면 완료 표시가 없는지 확인한다.

```sh
python3 tools/dev-check.py server -p af-desk-server --test codebase_gardener_bot_e2e
pnpm --dir app run e2e bot-approval-live.spec.ts
```

기존 가짜 실행기 시험은 경계값 확인에 쓴다. 사용자 여정은 실제 서버와 웹 클라이언트로 검증한다. 일반 프로젝트에는 Git 없는 임시 폴더를 쓴다. 코딩 프로젝트에는 격리한 저장소와 실제 `af`를 쓴다. 외부 모델과 서비스만 고정 응답으로 대체한다. 중복 차단과 검토 검사 중 하나를 시험 빌드에서 제거하면 해당 시험이 실패해야 한다.

각 이슈에서 구현 전 실패와 구현 뒤 통과 출력을 남긴다. 선별 시험은 루트에서 한 번에 하나씩 실행한다. 통과한 시험이 0건이면 수락하지 않는다. 병합 전 `python3 tools/dev-check.py changed-full`을 단독 실행한다. [회귀 점검](../../../docs/qa/regression-scenarios.md)과 [배선 검증 G1~G5](../../../docs/adr/0029-end-to-end-wiring-gates.md)를 적용한다. 실제 실행 명령, 커밋, 출력, 미실행 사유를 PR에 적는다.
