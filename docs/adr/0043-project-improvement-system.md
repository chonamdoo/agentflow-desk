# ADR-0043 프로젝트 개선

- **상태** 제안 (Proposed). 표시 이름은 `프로젝트 개선`으로 결정했다.
- **날짜** 2026-12-28
- **기준 커밋** `d4d3b7960e`
- **구현 명세** [P0 이슈별 파일, 입출력과 수락 시험](../../design/SPEC/notes/project-improvement-p0.md)

**코딩 점검은 코드 작업을 할 때만 실행한다.** 일반 프로젝트에서는 기록, 비용과 속도, 반복 실패, 문서와 교훈을 점검한다. 한 프로젝트에서 후보를 최대 3건까지 보여 준다. 독립 검토를 거쳐 소유자가 승인한 1건만 처리한다. 첫 코딩 적용 대상은 `agentflow-desk`다.

이 문서는 구현 제안이다. 기존 [실행 계약](../../design/SPEC/CONTRACTS.md)을 암묵적으로 바꾸지 않는다. **`P0-00b`의 `§25.3`(일반 빈 프로젝트 생성·용도·범위), `§26`(비코딩 초안·승인), `§28`(`projects.modes` 표지) 및 `ADR-0005` `D1` 부분 개정은 소유자 `design-change` 승인을 기록하고 정본(`CONTRACTS.md`, `ADR-0005`)에 반영했다**(2026-12-28). **`P0-05`·`P0-06`의 `§26`(`/api/projects/{projectId}/self-improvement/reports`·`/{reportId}`·`/{reportId}/refute`·`/{reportId}/select` 및 오류 코드)와 `§28`(`bots.project_improvement`·`bots.project_improvement_handoff`) 확장도 소유자 `design-change` 승인(2026-12-29 07:52 KST)을 기록하고 정본(`CONTRACTS.md`)에 반영했다.** `bots.project_improvement_handoff`는 `P0-06` 구현·검증이 끝날 때까지 `disabled`로 유지한다. P0-00a는 현행 계약 안에서 쓰기를 제한하므로 이 승인을 기다리지 않는다. 아래 예시와 기준값은 실측 결과가 아니다.

## 1. 사용자가 보는 이름과 동작

| 이름 | 사용자가 기대할 일 | 판단 |
|---|---|---|
| **프로젝트 개선** | 프로젝트에서 낭비를 찾아 고칠 방법까지 제안한다 | 기록부터 비용, 검토, 코드 변경까지 열 가지를 모두 담는다. 한 번만 실행해도 자연스럽다. |
| 자동 개선 | 정해진 시각에 알아서 고친다 | 예약은 잘 드러나지만 승인 없이 수정한다고 오해할 수 있다. |
| 프로젝트 점검 | 문제가 있는지 확인한다 | 읽기 전용 조사는 잘 드러나지만 고친 뒤 효과를 확인하는 단계가 빠져 보인다. |
| 코드 다듬기 | 코드를 읽고 정리한다 | 코드 정리에는 맞지만 기록 보존, 비용과 CI는 찾기 어렵다. |

`코드 정원사`를 네 플랫폼의 기본 표시 이름, 설명, 접근성 이름, 예시와 새 보고서에서 바꾼다. 이전 이름은 검색 별칭으로 받는다. 기존 봇은 템플릿 출처와 기본 이름이 모두 일치할 때만 새 이름으로 표시한다. 사용자가 붙인 이름, 과거 메시지, 스킬 버전 고정, 예약과 권한은 그대로 둔다.

- 템플릿 키 `codebase_gardener`, 기존 별칭, 슬러그 `codebase-gardener`와 번호 접미사, 스킬 ID `codebase-gardener`를 유지한다. 이름으로 권한을 판정하지 않는다. 서버가 기존 봇을 식별하고 설치 버전을 보존하는 근거는 `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:92`, `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:189`다.
- [ADR-0003](0003-ui-copy-and-naming.md)과 [ADR-0005](0005-unified-product-ia-conversational-bots-and-invisible-core.md)를 따른다. 프로젝트 설정의 **프로젝트 개선** 한 곳에서 설정한다. 기존 봇 추가 화면에서도 같은 기능을 연다. `대화`는 모든 프로젝트에 둔다. `작업 · PR`은 코딩 범위에서만 보인다. 봇과 스킬은 여러 프로젝트에서 재사용한다. 실행할 때마다 대상 프로젝트와 열람권을 확인한다(`design/SPEC/CONTRACTS.md:1694`).

### 1.1 프로젝트 용도별로 코딩 기능 열기

소유자가 프로젝트 용도(`projectMode`)를 정한다. 기존 프로젝트는 업그레이드 때 한 번만 `is_git_repo = true`이면 `coding`, `false`이면 `general`로 채운다. 기존 Git 프로젝트의 `작업 · PR`과 코드 위임을 유지한다. 이후 Git 상태(`isGitRepo`)가 바뀌어도 저장한 용도는 바꾸지 않는다. 빈 프로젝트는 일반과 코딩 중 고른다. `POST /api/projects/empty`에서 용도를 생략하면 기존처럼 코딩으로 만든다. 빈 일반 프로젝트 생성은 개정된 §25.3에 따라 제공한다.

**[ADR-0005](0005-unified-product-ia-conversational-bots-and-invisible-core.md) D1 부분 개정(P0-00b, 소유자 `design-change` 승인·반영).** 두 탭을 고정한 결정과 기존 주소 연결 규칙에 일반 프로젝트 예외를 둔다(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md:96,115`). 일반에서는 `작업 · PR`을 숨긴다. `/projects/$projectId?tab=github`로 들어오면 같은 프로젝트의 `대화`를 연다. 현재 주소에서 `tab=github`만 제거하고 “일반 프로젝트에서는 대화에서 결과를 볼 수 있어요.”라고 한 번 알린다. 확인을 요구하거나 작업·PR 자료를 요청하지 않는다. 코딩과 혼합은 두 탭과 기존 주소를 유지한다. 혼합은 허용한 코드 범위의 작업만 보여 준다.

| 용도 또는 대화 상태 | 허용할 점검과 안내 |
|---|---|
| 일반 `general` | Git이 있어도 범용 점검만 연다. “일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요.” |
| 코딩 `coding` | 범용 점검을 제공한다. 코드 작업은 실제 Git 저장소와 권한을 확인한 뒤에만 연다. 저장소가 없으면 “Git 저장소를 확인할 수 없어 코드 점검은 건너뛰었어요.”라고 알린다. |
| 혼합 `mixed` | 같은 조건을 소유자가 정한 코드 범위에만 적용한다. 문서 작업에는 코드 규칙과 `CI=true`를 넣지 않는다. 두 결과를 구분해 보여 준다. |
| 프로젝트 없는 대화 `projectless` | 프로젝트에 저장하는 값이 아니다. 일반 봇은 격리 공간에서 응답한다. 프로젝트 점검은 대상 선택까지 보류한다. 저장소 필수 봇과 코드 위임에는 “대상 코드 프로젝트를 먼저 골라 주세요.”라고 안내한다. |

- **코딩 전용**은 Git 이력, 테스트, CI, PR·이슈, 불필요한 코드 검사(SLOP), 아키텍처 규칙 검사, `af retro`와 `delegate-af` 코드 위임이다. 앱은 대상 밖의 탭과 버튼을 숨긴다. 서버는 스킬을 불러오거나 명령을 실행하기 전에 직접 요청과 예약도 검사한다. 대상이 아니면 건너뛴 이유를 반환한다. `502 af_retro_failed`를 내지 않는다.
- **범용 점검**은 허용된 기록과 문서만 읽는다. 6개월 기록 보존, 구독·비용·속도 효율, 반복 실패에서 뽑은 평가 사례, 문서·교훈 정돈을 다룬다. 소유자는 교훈 추가, 문서 수정 초안 작성, 봇 지침 갱신 중 한 건을 승인한다. 코드 위임이나 PR을 만들지 않는다.
- **원본 보호**는 모든 용도에 적용한다. 프로젝트에 연결한 폴더는 봇에 `ReadOnly`로만 제공한다. 서버가 직접 만든 격리 공간임을 확인해야 기존 쓰기 정책을 적용할 수 있다. 읽기 전용을 보장할 수 없으면 실행을 막는다. 소유자가 초안을 승인해도 봇에 원본 쓰기 권한을 주지 않는다.

**[ADR-0024](0024-scoped-bot-workspace-write.md) §2.3·§2.5 부분 개정안(P0-00a).** 기존 `Isolated → BotWorkspaceWrite` 행에서 Git이 없는 프로젝트 폴더와 그 하위 경로를 뺀다(`docs/adr/0024-scoped-bot-workspace-write.md:54,72-74,108`). 서버가 직접 만든 격리 공간을 작업 폴더(`cwd`)로 쓸 때만 이 행을 적용한다. 기존 `workspace_write` 봇의 저장 설정은 유지한다. Git이 없는 프로젝트에 연결된 Claude·Codex 봇은 배포 후 첫 호출부터 `ReadOnly`로 실행한다. AGY는 `providers.agy_read_only`가 `disabled`이면 실행 전에 거절한다. 저장소와 확인할 수 없는 경로의 제한은 유지한다.

| 선택 | 이점과 영향 | 비용과 판단 근거 |
|---|---|---|
| **`projectMode`를 저장한다** | Git으로 관리하는 문서와 혼합 프로젝트도 구별한다. | DB 이전과 네 앱의 변경이 필요하다. 기존 `kind`와 Git 상태에는 코드 범위가 없다(§1.2 3번). |
| 매번 `isGitRepo`로 추정한다 | 새 필드 없이 Git 유무를 판단한다. | 문서 폴더에 Git을 연결하면 코드 기능까지 열린다. 혼합 범위를 표현할 수 없다. |
| **서버의 `workspace_isolation`에서 `cwd`를 판정한다** | 1:1 대화, 세션과 방에서 같은 쓰기 조건을 적용한다. | 호출부가 경로 출처를 전해야 한다. 기존 공통 권한 판정을 재사용한다(§1.2 1번). |
| 프로바이더마다 경로를 검사한다 | 실행 인자를 만드는 곳에서 막을 수 있다. | 사전 검사와 앱에 보이는 권한이 실제 실행과 달라질 수 있다. 같은 검사를 어댑터마다 유지해야 한다. |

### 1.2 P0에서 고칠 네 가지 문제

기준 커밋의 코드에서 다음 경로를 확인했다. 실제 문서 손상 여부와 오류 발생 횟수는 [미확인]이다.

1. **일반 폴더에서 쓰기 권한이 넓어진다.** 경로를 확인할 수 있고 현재 폴더에 `.agent-flow`가 없으며 자신과 조상 폴더에 `.git`이 없으면 일반 폴더도 `BotCwdKind::Isolated`가 된다. 쓰기가 허용된 봇(1:1 대화와 쓰기 가능 세션의 @봇 호출)은 `BotWorkspaceWrite`를 유지한다. Git으로 복구할 수 없는 원본을 덮어쓸 위험이 있다. P0-00a에서 이 경로부터 닫는다.
   - 폴더 판정과 세션 호출은 `server-rs/crates/af-desk-server/src/workspace_isolation.rs:436-456,480-499`와 `server-rs/crates/af-desk-server/src/session_runner.rs:7363-7377`에 있다.
   - 쓰기 조건과 권한 판정은 `server-rs/crates/af-desk-server/src/providers/mod.rs:710-724,2664-2693`에 있다.
2. **저장소가 필요한 점검이 먼저 실행될 수 있다.** `refresh`에서 `af retro`가 실패하면 `502 af_retro_failed`가 나온다. 로컬 이력 역추적과 `arch-proposals` 경로는 [ADR-0014](0014-declarative-architecture-ci-and-self-improvement-rules.md) §3.4에 따라 제거했다.
   - `GET /api/af/retro/proposals?project=<id>`도 프로젝트를 조회한 뒤 `af retro`를 호출한다. 요청별 분기는 `server-rs/crates/af-desk-server/src/self_improvement/mod.rs`의 `handle_af_retro_proposals_get`과 `handle_project_refresh`에 있다.
   - 서버는 `코드 정원사`의 기본 스킬로 `1.0.0`을 지정한다. 이 스킬은 대상 확인 없이 `git log -n 100 --stat`를 지시한다. 고정 버전에도 서버가 실행 전에 같은 제한을 적용해야 한다(`server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:66-67,137-138`, `skills/desk/codebase-gardener/1.0.0/SKILL.md:24-30`).
3. **프로젝트 생성과 네 플랫폼의 판단이 다르다.** 빈 프로젝트를 만들면 항상 Git을 초기화하고 빈 커밋을 만든다. 기존 `kind`와 `isGitRepo`로는 프로젝트 용도를 구분할 수 없다(`server-rs/crates/af-desk-server/src/routes_batch2/empty_project.rs:25-42,101-106`, `server-rs/crates/af-desk-db-core/src/models.rs:84-119`, `app/packages/contracts/src/entities/project.ts:40,118-123`).
   - 웹은 `orchestrator`가 아닌 프로젝트 세션에서 봇 자동완성을 숨긴다. 서버는 직접 입력한 `@봇`을 처리한다(`app/apps/web/src/components/composer/composer.tsx:523-525`, `app/apps/web/src/components/composer/use-suggestions.ts:115-116`, `server-rs/crates/af-desk-server/src/session_runner.rs:7585-7589`).
   - 웹의 프로젝트 설정은 Git 여부를 구분하지 않고 점검 화면을 연다. 코드 위임 창은 프로젝트 목록의 첫 항목을 기본으로 고른다(`app/apps/web/src/routes/project.tsx:879`, `app/apps/web/src/components/bots/bot-delegate-af.tsx:141,154,294-298`).
   - Mac은 `is_git_repo`를 받지만 GPUI 화면 코드에서 읽는 곳은 0건이다. 점검 버튼도 이 값을 보지 않는다(`experiments/desk-gpui/crates/desk-protocol/src/types.rs:495-496`, `experiments/desk-gpui/crates/desk-gpui/src/main.rs:25814-25833`).
   - Android `ProjectDto`에는 `isGitRepo`가 없다. iOS는 저장소 탭에서 Git 여부를 문구로 표시한다(`mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/dto/ApiDtos.kt:309-321`, `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ProjectWorkspace.swift:264-267`).
4. **문서 작업도 코드 위임으로 보내면 막힌다.** 문서용 `doc-stage1`이 있어도 `delegation.rs`는 `is_real_git_repo`부터 확인한다. Git이 없으면 `not_a_git_repo`로 코딩 세션 초안을 돌려준다. 코드 위임 검사는 유지한다. 일반 문서 요청은 그 전에 비코딩 승인으로 보낸다(`server-rs/crates/af-desk-server/src/features/af_cli/compositions.rs:306-320`, `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs:1048-1069`).

### 1.3 설정은 세 가지다

| 설정 | 화면 예시 | 동작 |
|---|---|---|
| 점검 항목 | 작업 도구의 대기 시간 줄이기 | 아래 항목 중 하나 이상을 체크한다. 지원하지 않는 항목은 숨긴다. |
| 실행 시각 | 지금 한 번 / 매주 월요일 오전 9시, 서울 | 시간대와 다음 실행 시각을 함께 보여 준다. 예약은 처음에 꺼 둔다. |
| 확인 기준 | **매번 확인**<br>내 작업에 구독 잔량 **30%** 남기기 | 같은 항목에서 남길 비율을 0~100% 정수로 정한다. 100%면 구독을 쓰는 예약을 보류한다. |

`매번 확인`은 변경할 때마다 소유자에게 승인을 받는다는 뜻이다(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md:243-244`). 새 승인 모드나 쓰기 권한을 만들지 않는다. 저장한 값이 실행에 반영될 때만 해당 설정을 제공한다.

> **프로젝트 개선**
>
> 기기 3대 중 2대의 기록을 확인했어요. 한 대는 최근 30일 기록만 남아 있어요.
> 같은 파일을 12번 읽는 데 총 40초가 걸렸어요. 몇 번을 줄일 수 있는지 더 살펴볼게요.

결과는 요청한 **대화**에 보낸다. 조치할 수 있는 항목만 **확인**에 올린다. 두 화면이 같은 승인 ID를 써서 한 번만 처리한다. 대기 시간, 한도 대기, 단순 보고는 건수에서 뺀다. 앱만 승인·거절·전송·머지 버튼을 그린다. 읽기 전용 기기에는 결과만 보인다. 내부 동사, 식별자, 해시와 판정 원문은 접힌 진단 영역 **문제 해결 정보**에 둔다. 근거는 `docs/design/nara/README.md:27`, `docs/design/nara/README.md:30`, `docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md:98`, `docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md:269`다.

## 2. 열 가지 점검이 공유하는 경로

아래는 코딩 프로젝트의 전체 목록이다. 범용 점검은 `history`, `compute`·`tools`·`cost`의 사용 기록, `recurrence`를 재사용한다. 문서·교훈 정돈에는 허용된 문서와 교훈을 직접 대조한다. 별도 탭, 예약 엔진, 승인 목록을 만들지 않는다. 아래 번호는 §3의 부품을 가리킨다. 개선 기능으로 새로 배정하는 예약은 ⑤를 거친다. 모든 변경은 ②③⑥을 거친다.

| 점검 항목 | 내부 키 | 처음 확인할 근거와 오판 방지 기준 | 주로 쓰는 부품 |
|---|---|---|---|
| 기기별 작업 기록 확인하기 | `history` | 보존 설정과 실제로 읽은 기간을 나눠 표시한다. 이미 지운 기록의 복구를 약속하지 않는다. | ① |
| 컴퓨터 부하 줄이기 | `compute` | CPU 부하, 메모리, 대기 중인 작업 수를 같은 시각에 대조한다. 기기 전체 부하만으로 특정 작업을 지목하지 않는다. | ①②⑤ |
| 도구 대기 시간 줄이기 | `tools` | 도구별 누적 시간, 느린 쪽 5% 경계(p95), 중복과 재시도를 구분한다. 겹친 호출의 합계를 실제 절약 시간으로 쓰지 않는다. | ①② |
| 앱이 느려지는 곳 찾기 | `performance` | 큰 계정, 느린 망, 구형 기기, 오프라인을 따로 재현한다. 같은 조건의 전후 수치를 비교한다. | ②④⑤ |
| 반복 실수 줄이기 | `recurrence` | 별개 작업에서 같은 실패가 재현되는지 확인한다. 기록을 다시 읽은 횟수는 빼고 센다. | ①⑦ |
| 쓰지 않는 코드 찾기 | `unused_code` | 기준 커밋의 전체 파일 목록에서 검사·제외·미확인 수가 맞아야 전수 검사로 표시한다. 제외 사유를 남긴다. | ③④ |
| 서버 비용과 응답 시간 줄이기 | `cost` | 같은 요청량에서 청구액과 지연을 함께 비교한다. 모델 사용료와 서비스 비용을 나눈다. | ②③④⑥ |
| 오래된 PR과 이슈 정리하기 | `backlog` | 모든 페이지를 대조한다. 최근 7일 내 관리자가 활동한 건은 제외한다. | ③⑥ |
| 느리거나 가끔 실패하는 시험 찾기 | `tests` | 같은 조건에서 10회 결과와 최근 30일의 실제 결함 발견 이력으로 유지·축소·삭제를 판단한다. P0에서는 기존 결과만 읽는다. | ②③⑦ |
| CI 시간 줄이기 | `ci` | 병렬 작업 시간의 합과 완료까지 가장 긴 의존 경로를 구분한다. 실행 환경별 최근 30일 시간과 비용을 따로 비교한다. | ②⑤⑥ |

## 3. 공통 부품 일곱 가지

아래는 제안하는 Rust 자료형이다. JSON 필드명은 `camelCase`, 열거값은 `snake_case`다. `Option<T>`의 빈 값은 `null`이다. 시각은 UTC Unix 밀리초, 구간은 시작 포함·끝 제외다. 버전이 다르거나 모르는 요청 필드가 있으면 거절한다. 공유 형식은 `af-protocol`에 한 번만 정의한다. 판정은 Rust 호스트가 맡는다.

### ① 기기별 6개월 기록 수집과 보존 점검

```rust
struct Span { from_ms: i64, until_ms: i64 }
struct HistorySource {
    device_id: String, source_id: String, installed: Option<bool>,
    retention_from_ms: Option<i64>, last_sync_ms: Option<i64>,
    covered: Vec<Span>, cursor: Option<String>,
}
struct HistoryEvent {
    project_id: String, device_id: String, source_id: String,
    origin_id: String, observed_ms: i64, conversation_id: Option<String>,
    run_id: Option<String>, tool_id: Option<String>, evidence_ref: String,
}
```

- 소유자가 허용한 프로젝트와 기기의 기록 원본만 읽는다. 로그인 파일과 자격 증명은 열지 않는다. 기기에는 원문을 둔다. 서버에는 비밀을 제거한 수치와 출처를 찾을 수 있는 참조만 보낸다. 수집 전 기기마다 명령줄 도구 설치 여부와 보존 설정을 확인한다.
- 기준 시각에서 UTC 달력으로 6개월을 뺀다. 같은 날짜가 없으면 그달 말일을 쓴다. 설정상 가장 오래 남는 시각(`retentionFromMs`)과 실제 읽기를 마친 구간(`covered`)을 각각 비교한다. 겹친 구간을 합친 뒤 목표 구간에서 뺀 차이가 누락 구간이다. 활동이 없는 날도 읽기 성공 기록이 있으면 누락이 아니다.
- 원본이 부여한 안정적인 사건 ID를 쓴다. 같은 기록을 복제한 기기는 원본의 `sourceId, originId`를 보존한다. 같은 프로젝트에서 같은 두 값은 한 건으로 세고 관측 기기 목록만 합친다. 동일성을 입증할 수 없으면 합산에서 빼고 미확인으로 둔다. 수집 결과와 다음 읽기 위치를 함께 저장한다. 중간 실패 때 같은 페이지부터 다시 읽는다.
- 보존 기간이 6개월보다 짧으면 변경안을 제시한다. 설정 변경은 기기별 승인을 받는다. 연결 해제 시 수집을 멈춘다. 삭제 요청이나 보존 기한 만료 시 해당 자료와 파생 참조를 지우고 관련 판정을 무효화한다. 삭제한 사건은 재수집하지 않는다. 접근권과 삭제 여부는 재연결 때 다시 확인한다.

### ② 변경 전후 측정 기록

```rust
struct Observation {
    commit: Option<String>, environment: String, input_digest: String,
    value: f64, samples: u32, evidence_refs: Vec<String>,
}
struct ImprovementMeasurementRecord {
    id: String, project_id: String, check: String, target: String,
    metric: String, unit: String, lower_is_better: bool,
    before: Observation, after: Option<Observation>,
    improvement: Option<f64>, improvement_pct: Option<f64>,
    reproduce: Vec<String>, rollback: String,
    verified_scope: Vec<String>, unverified_scope: Vec<String>,
}
```

한 기록에는 지표 하나만 담는다. `value`는 0 이상의 유한한 수다. 표본은 1개 이상이고 출처와 재현 절차가 필요하다. 재현 절차는 설명 자료다. 기록을 읽는 것만으로 명령을 실행하지 않는다.

코드 점검에는 기준 커밋이 필수다. 범용 점검에서는 커밋 필드를 `null`로 두고 기록 ID와 문서·지침 버전으로 근거를 대조한다. 검토와 승인에는 대상과 근거의 해시를 함께 묶는다. 원본이 바뀌면 다시 검토한다.

- 변경 전에는 `after`, `improvement`, `improvementPct`를 모두 `null`로 둔다. 표본이 없으면 기록을 만들지 않고 누락 이유를 남긴다. 추정 절감량은 실측값에 넣지 않는다.
- 같은 대상, 지표, 단위, 계산법, 기기·도구 버전, 입력, 표본 수를 맞춘다. 다른 조건을 비교할 때는 미확인 범위에 차이를 적고 개선량과 개선율을 모두 비운다.
- 낮을수록 좋은 지표의 개선량(`improvement`)은 `before.value − after.value`다. 높을수록 좋으면 부호를 바꾼다. 개선율(`improvementPct`)은 `100 × improvement / before.value`다. 기준이 0이면 차이만 보인다. 악화한 값도 보존한다. 예를 들어 같은 조건에서 30회씩 측정한 2,310ms와 1,540ms의 차이는 770ms(33.3%)다.

### ③ 독립 반증 검토

```rust
enum RefutationVerdict { Proceed, Keep, NeedsCheck }
struct Refutation {
    proposal_id: String, revision: u64, base_sha: Option<String>, evidence_digest: String,
    proposer_id: String, reviewer_id: String, review_turn_id: String,
    checks: Vec<String>, evidence_refs: Vec<String>, counter_evidence: Vec<String>,
    unchecked: Vec<String>, verdict: RefutationVerdict,
}
```

호스트가 제안자와 별개인 검토자에게 원자료와 재현 절차를 준다. 검토자는 새 읽기 전용 대화에서 제안이 틀린 이유를 찾는다. 제안자의 대화 상태나 결론을 이어받지 않는다. 호스트가 실행한 주체와 턴으로 독립성을 확인한다. 이름만 다른 같은 실행과 모델의 자기 신고는 인정하지 않는다.

| JSON 판정 | 조건 | 다음 동작 |
|---|---|---|
| `proceed` | 독립 검토자가 필수 검사를 모두 마쳤고 유지할 근거가 없다 | 소유자에게 한 건을 고르게 한다. 아직 실행할 수 없다. |
| `keep` | 실제 사용처, 회귀 방지 역할이나 비용 증가 등 반례가 있다 | 유지 이유를 남기고 이번 후보를 닫는다. |
| `needs_check` | 검토 없음, 시간 초과, 독립성 미확인, 근거 부족, 알 수 없는 판정, 버전 불일치 | 확인할 내용을 대화에 남긴다. 승인 생성과 실행을 모두 막는다. |

코드를 삭제하기 전에는 직접·간접 참조, 설정과 진입점, 생성 코드와 빌드, 동적 로딩, 외부 사용자, 회귀 방지 역할을 검사한다. 비용은 누락된 청구 항목과 다른 곳으로 옮긴 비용을 확인한다. 성능은 캐시, 입력량과 동시 작업 차이를 확인한다. 검토자는 검사별로 확인 방법과 근거 참조를 남긴다. 필수 항목이 하나라도 빠지거나 근거 참조가 비면 호스트가 `needs_check`로 판정한다. 후보 내용, 커밋, 근거가 바뀌면 다시 검토한다. 기존 자기 검토 금지를 유지한다(`server-rs/crates/af-desk-server/src/self_improvement/retro_proposals.rs:2057`). 선택형 검토가 꺼진 경우도 통과시키지 않는다(`server-rs/crates/af-desk-server/src/triangulation.rs:201`).

### ④ 오래 걸리는 조사를 같은 대화에서 이어 가기

```rust
enum HuntState { Ready, Running, Waiting, Paused, Stopped }
struct Hunt {
    project_id: String, goal_id: String, conversation_id: String, revision: u64,
    state: HuntState, next_at_ms: Option<i64>, cursor: Option<String>,
    active_run_id: Option<String>, pending_approval_id: Option<String>,
    seen: Vec<String>, empty_rounds: u8,
}
```

한 프로젝트의 같은 목표에는 진행 중인 조사 하나만 둔다. 전용 대화 참조와 조사 위치를 Desk에 보존한다. 봇과 프로젝트의 기존 대화에서 같은 결과를 연다.

1. 1~2시간마다 서버가 정지 상태, 권한, 예산, 진행 중인 작업과 승인 대기를 확인한다. `(projectId, goalId, nextAtMs)`를 한 번만 선점한다. 버전이 달라졌거나 다른 실행이 있으면 시작하지 않는다.
2. 실행 중에는 같은 프로젝트에서 새 조사를 겹쳐 시작하지 않는다. 재기동 후 기존 실행의 종료 여부를 먼저 대조한다. 불명확하면 기다린다. 놓친 예약을 몰아서 실행하지 않는다.
3. `(projectId, check, target, 원인)`으로 후보를 구분한다. 새 근거는 기존 후보를 갱신한다. 승인 대기 중에는 다시 요청하지 않는다.
4. 범위를 끝까지 읽고 새 후보가 없을 때만 빈 회차를 하나 더한다. 새 후보가 나오면 0으로 되돌린다. 오류, 보류, 같은 사전 검사 결과로 건너뛴 회차는 세지 않는다. **연속 2회 비면** 다음 예약을 지우고 조사를 끝낸다. 정기 점검 설정은 유지한다.
5. 사용자가 멈추면 다음 재개를 취소한다. 진행 중인 코딩 작업의 중단은 기존 조작에 맡긴다. 조사 종료를 코딩 완료로 표시하지 않는다.

기존 자동화의 중복 방지 기준과 봇 예약의 사전 검사 경로를 활용한다(`server-rs/crates/af-desk-server/src/automations_catalog.rs:35`, `server-rs/crates/af-desk-server/src/schedule.rs:4316`). 일반 자동화의 시간 예약은 하루 1회 기본값을 유지한다. 짧은 재개 주기는 활성 조사 안에서만 쓴다.

### ⑤ 사용자가 직접 하는 작업에 자원 먼저 배정하기

```rust
struct QuotaWindow {
    account_id: String, auth_generation: i64, window_id: String, observed_ms: i64,
    reset_ms: Option<i64>, remaining_bp: Option<u16>, required_bp: Option<u16>,
}
struct BudgetProbe {
    interactive: bool, exclusive_busy: bool, cpu_busy_ratio: Option<f64>,
    ram_used_ratio: Option<f64>, reserve_pct: u8, windows: Vec<QuotaWindow>,
    sampled_ms: i64, uses_subscription: bool, heavy: bool, active_jobs: u32,
}
enum Admission { Start, Wait, Reprobe }
```

- 사용자가 직접 작업하면 새 백그라운드 작업은 기다린다. 실행 중인 조사는 다음 안전한 지점에서 양보한다. 전체 시험, 에뮬레이터 등 공유 자원을 쓰는 작업은 단독으로 실행한다.
- 기본값으로 CPU 부하가 70% 이상이면 추가 병렬 실행을 보류한다. 메모리 사용률이 80% 이상이면 무거운 조사를 보류한다. 값이 없거나 오래됐으면 다시 측정한다. 서버의 기존 경고 기준 85%와 90%는 유지한다. CPU 값은 1분 평균 부하를 코어 수로 나눈 값이다(`server-rs/crates/af-desk-server/src/host_resources.rs:27`, `server-rs/crates/af-desk-server/src/host_resources.rs:436`).
- 1bp는 0.01%다. 잔량과 작업 상한의 범위는 0~10,000bp다. 적용되는 5시간·주간·모델별 각 한도에서 이미 예약한 몫을 뺀 잔량이 보존량보다 커야 한다. 이번 작업의 상한을 빼도 `reservePct × 100` 이상 남아야 한다. 동시에 배정할 때 같은 몫을 두 번 쓰지 않도록 계정별로 한 번에 확보한다. 취소·정산 때 해제한다.
- 잔량, 적용 한도, 초기화 시각이나 작업 상한을 모르면 구독을 쓰는 새 작업을 보류한다. 초기화 시각에는 다시 조회한다. 시작과 결과 채택 직전에 계정, 인증 세대, 이용권과 모든 한도를 확인한다. 사용 제한이 하나라도 남아 있으면 보류한다. 사용자 표시용 반올림 값은 배정에 쓰지 않는다(`design/SPEC/CONTRACTS.md:1156`, `server-rs/crates/af-desk-server/src/features/read_api/usage_summary.rs:233`).

기존 한도별 관측값 저장과 이어 하기 대기를 재사용한다(`server-rs/crates/af-desk-db-usage/src/write_usage.rs:795`, `server-rs/crates/af-desk-server/src/limit_resume.rs:93`). 인증 세대가 바뀌면 이전 응답을 폐기한다. 예를 들어 5시간 한도에 60%가 남아도 주간 잔량이 30%면 보존량 30%에서 새 작업을 시작하지 않는다.

### ⑥ 효과와 위험에 따른 제안 순서와 소유자 승인

```rust
enum Risk { Low, Medium, High }
struct Proposal {
    id: String, project_id: String, revision: u64, base_sha: Option<String>,
    action: String, target_digest: String, measurement_ids: Vec<String>,
    impact: u8, risk: Risk, evidence_digest: String,
    refutation: Option<Refutation>, approval_id: Option<String>,
}
struct CloseTarget { id: String, updated_ms: i64 }
struct ClosePreview {
    listing_digest: String, targets: Vec<CloseTarget>, comment_drafts: Vec<String>,
}
```

같은 기간과 단위에서 측정한 낭비의 비중을 효과 점수로 쓴다. 효과 점수는 `ceil(5 × 대상 낭비량 / 전체 낭비량)`으로 1~5점을 준다. 분모가 없거나 효과가 0이면 순위를 보류한다. 위험 가중치는 쉽게 되돌리는 국소 변경 3, 여러 모듈에 걸친 변경 2, 보호 대상이나 복구가 어려운 변경 1이다. 조건이 겹치면 더 높은 위험을 적용한다. 우선순위는 효과 점수와 위험 가중치를 곱한 값이 큰 순이다. 동점은 위험이 낮은 순, 근거가 많은 순, ID 오름차순이다. 예상과 실측을 나누고 위험이 큰 항목은 별도로 표시한다. 순위는 권한을 바꾸지 않는다.

1. 한 번에 최대 3건만 보여 준다. 소유자가 1건을 고르면 대상, 기대 효과, 위험과 되돌리는 방법을 표시한다. 변경할 때마다 앱에서 소유자가 승인한다. **결제, 인증, 데이터 이전, 데이터 삭제와 일괄 닫기**는 설정과 무관하게 건별 또는 명시한 묶음별로 소유자가 승인해야 한다. 정책상 금지한 작업은 승인으로 열 수 없다.
2. 일괄 닫기는 목록 전체를 대조한 뒤 **20건과 댓글 초안 3개**를 먼저 보여 준다. 대상이 더 적으면 실제 건수만 보인다. 승인 범위는 보인 최대 20건으로 한정한다. 다음 묶음은 새로 승인받는다. 댓글은 초안으로만 두고 보내기는 별도로 승인받는다.
3. 실행 직전에 대상 ID별 갱신 시각과 최근 7일 관리자 활동, 목록 버전을 다시 확인한다. 달라지면 남은 작업을 멈추고 다시 보여 준다. 일부 처리 뒤 결과가 불명확하면 자동 재전송하지 않는다.
4. 호스트가 승인 원문, 프로젝트 용도와 범위, 원본 버전, 대상, 근거, 판정, 정책 세대, 만료와 정지를 다시 확인한다. 승인 한 건을 한 번만 소비한다.
5. 코딩 변경은 기존 `delegate-af`만 쓴다. 변경 한 건마다 하위 이슈, 브랜치, PR을 하나씩 둔다. 완료는 해당 작업의 `run.done`과 기존 검증 조건으로 판단한다(`design/SPEC/CONTRACTS.md:1826-1827`).
6. 범용 변경은 기존 봇의 행동별 승인을 쓴다. 일반 대화는 응답으로 끝낸다. 비코딩 산출물은 `deliverable.sealed`로 확인한다. 코딩 완료로 표시하지 않는다(`design/SPEC/CONTRACTS.md:1778-1783,1825`).

### ⑦ 반복 실패를 편집 가능한 평가 사례로 만들기

```rust
struct EvalCase {
    id: String, project_id: String, revision: u64, failure_key: String,
    source_run_ids: Vec<String>, evidence_refs: Vec<String>,
    input_ref: String, expected: String, check_id: String,
    baseline_commit: Option<String>, candidate_commit: Option<String>,
    measurement_ids: Vec<String>,
}
```

같은 프로젝트에서 같은 실패가 서로 다른 실행 2건 이상에 나타나면 초안을 하나 만든다. 기존 누적 근거를 재사용한다(`server-rs/crates/af-desk-server/src/self_improvement/retro_proposals.rs:998`). 재전송과 같은 실행의 재시도는 제외한다.

1. 비밀을 지운 최소 입력, 기대 동작과 허용된 검사 ID를 보여 준다. 사용자가 편집하면 새 버전을 만들고 이전 점수는 새 버전에 쓰지 않는다. 출처는 임의로 고치지 못한다.
2. 고정 입력으로 기존 버전에서 실패부터 재현한다. 재현하지 못하면 미확인으로 남긴다. 임의 명령, 실제 결제, 유료 모델 호출은 허용하지 않는다.
3. 같은 판정기로 변경본과 기존 회귀 사례를 다시 검사한다. 실패에서 성공으로 바뀌고 다른 사례가 나빠지지 않아야 개선으로 기록한다. 지침이나 규칙을 자동으로 고치지 않는다.
4. 공장 지표로 표현할 수 있는 사례만 `EvalFixture`로 변환해 `af-factory-eval score <fixtures-dir>`로 채점한다. 이 명령은 저장한 결과를 채점한다. 재현 실행은 별도로 증명한다(`server-rs/crates/af-factory-eval/src/lib.rs:23`, `server-rs/crates/af-factory-eval/src/lib.rs:137`).

## 4. 무엇을 남기고 무엇을 지울 수 있는가

[ADR-0002 §2.3](0002-deletable-harness-working-bots-and-rust-core.md)과 `design/SPEC/IMPLEMENTER-GUIDE.md:69`를 따른다. Class A는 권한과 증거를 보호한다. 필수 판정과 독립 검토 하한은 Class J에 둔다. Class B는 탐색을 돕는 교체 가능한 부분이다.

| 부품 | Class A 영구 코어와 Class J 판정 | Class B 보조 기능 | 삭제 조건(Unship) |
|---|---|---|---|
| 기록 | 열람권, 출처, 중복 방지, 삭제 | 기기별 보존 설정 탐지기 | 원본이 같은 누락 구간과 삭제 이력을 제공하고 재수집 시험을 통과한다. |
| 측정 | 원본 연결, 단위, 비교 가능성 | 파일 변환기와 병목 탐색 규칙 | 원본 도구가 같은 입력에서 같은 수치와 누락 사유를 낸다. |
| 반증 | 독립성, 판정 누락 차단(J), 버전 결속 | 질문 문구와 검토자 추천 | 기본 검토기가 같은 반례를 찾고 자기 검토와 누락을 모두 거절한다. |
| 장기 조사 | 실행 선점, 정지, 재기동 대조 | 재개 주기, 빈 회차 상한 | 기존 예약기가 중복·재시작·빈 회차 시험을 모두 통과한다. |
| 자원 | 소유자가 정한 한도, 잔량 재조회, 초과 차단 | 부하 기준값과 배정 순서 추천 | 호스트 배정기가 같은 경합에서 직접 작업 우선과 보존량을 지킨다. |
| 제안 | 보호 대상, 승인 원문과 1회 소비, 완료 판정 | 점수와 정렬 | 기존 확인 목록에서 같은 후보 순서와 묶음 미리보기를 제공한다. |
| 평가 | 사례 출처, 버전과 결과, 비용 승인 | 실패 묶기와 초안 작성 | 기본 평가기가 같은 실패를 한 번만 묶고 수정 이력과 회귀 결과를 보존한다. |

보조 기능은 `self_improvement`의 단일 진입점에서 끈다(`server-rs/crates/af-desk-server/src/self_improvement/mod.rs:26`). `AFDESK_B_OFF=1`이면 새 탐색과 권유를 중단한다. 프로젝트 범위 검사와 원본 쓰기 차단은 Class A에 두고 계속 적용한다. 기존 근거 조회, 정지, 삭제, 승인 재검증과 차단 시험도 유지한다. Class A가 추천 기준값을 읽지 않는다. 3~6개월마다 또는 주요 도구 출시 때 같은 고정 입력으로 대조한다. 조건을 충족하면 보조 코드와 중복 시험만 함께 제거한다.

## 5. 구현 순서와 첫 적용

**P0은 원본 보호를 먼저 적용한 뒤 읽기 전용 조사와 소유자가 승인한 한 건까지 연다.** P0-01~03은 로컬 파일만 읽는다. [P0 구현 명세](../../design/SPEC/notes/project-improvement-p0.md)에 이슈별 수정 경로와 S1~S5 수락 기준을 적었다. 번호는 계획용이다.

| 이슈 | 작업 단위 | 다음 단계로 넘어가는 조건 |
|---|---|---|
| P0-00a | 단독 긴급 PR로 Git이 없는 프로젝트의 원본 쓰기 차단과 ADR-0024 §2.3·§2.5 개정 | Rust에서 원본 보호와 격리 공간 쓰기를 검증하고 즉시 배포한다. §25.3·DB·화면 변경과 분리한다. |
| P0-00b | §25.3·§26·§28 및 ADR-0005 D1 소유자 `design-change` 승인·정본 반영 완료. 용도 저장, 코딩 범위 판정, 문서 초안 승인 구현 | 서버와 네 앱에서 생성·이전, 웹 봇 자동완성, S1~S5의 허용·차단 경로를 확인한다. |
| P0-01 | `af-protocol`, `af-desk-tools run-outcomes`에 측정 형식과 6개월 보존 점검 추가 | 누락 기간과 보존 설정을 구분하고 기존 출력은 바이트 단위로 유지한다. |
| P0-02 | 기기 부하와 도구 시간 집계 | 같은 표본과 호출을 한 번만 세고, p95와 합계를 재현한다. |
| P0-03 | 시험·CI 실행 시간과 변경 전후 비교 | 병렬 시간을 중복 계산하지 않고 실패한 실행으로 개선을 주장하지 않는다. |
| P0-04 | 네 플랫폼의 이름과 범위 표시, 범용 점검 네 가지와 코딩 보고 연결 | 기존 봇을 다시 설치하지 않아도 찾는다. 두 범위에서 합쳐 최대 3건을 보고한다. |
| P0-05 | 독립 검토와 근거 확인 | 서버가 독립성을 확인하지 못하면 보고만 한다. |
| P0-06 | 한 건 승인 후 범용 행동 또는 코드 위임 실행 | 동시 승인에도 한 번만 처리한다. 두 경로의 결과를 구분하고 S1~S5 전체를 검증한다. |

**P1**에서 기기별 자동 수집, 작업별 측정, 세 설정의 저장과 재조회, 잔량 기반 배정, 장기 조사와 순위 목록을 연결한다. 기기 두 대의 중복 기록, 서버 재시작, 동시 예약, 잔량 부족, 빈 회차 2회, 승인 대기를 재현한다. 설정을 바꾼 뒤 실제 실행이 달라져야 한다. 지원하지 않는 환경은 기존 `capabilities`로 진입을 막는다.

**P2**에서 전수 검사, 서비스 청구 자료 대조, 간헐적 실패 재현, 평가 사례 편집, 일괄 정리 미리보기와 변경 후 회귀 추적을 연다. 일부 목록 누락, 승인 뒤 새 활동, 평가 입력 변경, 회귀 발생 시 실행을 막는 시험이 필요하다. 아래 두 기능은 별도 결정이 날 때까지 계속 닫아 둔다.

| 소유자가 별도로 승인할 계약 | 현재 거부 근거 | 열기 전에 필요한 일 |
|---|---|---|
| 자동 머지 | `auto_merge=true`는 검증에서 거절한다. `autoMerge: true`는 `409 auto_merge_unavailable`이다. `is_auto_merge_eligible()`은 항상 `false`다(`design/SPEC/CONTRACTS.md:829`, `server-rs/crates/af-factory-core/src/limits.rs:184`, `server-rs/crates/af-factory-core/src/state.rs:525`). | 사람만 머지한다. 소유자의 명시적 승인 후 설계 변경 절차로 §7.7과 §16.6을 개정한다. 중단·검증·공장 루프 모델에서 반례 0건과 변이 검출을 확인한다. |
| 구독을 쓰는 반복 실시간 평가 | `af-factory-eval run`은 유효한 한도를 줘도 `live_eval_manual_only`, 종료 코드 2, 실제 호출 0회다(`server-rs/crates/af-factory-eval/src/lib.rs:391`, `server-rs/crates/af-factory-eval/src/lib.rs:518`). | 소유자가 대상, 비용 상한, 중단 조건과 실행 계약 변경을 명시적으로 승인해야 한다. 현행 실측 예외는 이슈에 소유자 승인을 기록한 뒤 칸마다 한 번만 허용한다. 자동 시험과 CI에서는 쓰지 않는다(`design/SPEC/IMPLEMENTER-GUIDE.md:65`). |

일반 변경 승인, 남은 구독량, P2 진입으로 두 기능이 열리지 않는다. 계약과 충돌하면 해당 구현을 멈추고 [설계 변경 절차](../../design/SPEC/IMPLEMENTER-GUIDE.md#8-설계-변경-절차)를 따른다.

### 이번 주에 agentflow-desk에서 해 볼 일

아래는 서울 시간(`Asia/Seoul`) 기준 운영 제안이다. 실제 등록·실행 여부와 절감량은 [미확인]이다. 첫날에는 기존 봇의 읽기 전용 권한, 등록된 예약과 시간대를 확인한다. 새 명령이 준비되기 전에는 이미 남은 자료만 사람이 대조한다. 새 예약은 소유자가 직접 켠다. P1을 적용하기 전에는 소유자가 부하와 잔량을 확인한 경우에만 구독을 쓰는 점검을 실행한다. 확인이 어려우면 예약을 끄고 기존 자료만 읽는다.

| 시각 | 점검 | 이번 주에 남길 결과 |
|---|---|---|
| 첫날, 첫 실행 전 | 기기별 기록 보존 | 읽을 수 있는 기간과 빠진 구간, 설정 변경 초안 |
| 매일 02:00 | 기기 부하 → 도구 대기 | 같은 시간대의 부하, 대기 수와 느린 호출. 수요일에는 아래 점검을 이어서 한다. |
| 매일 03:00 | 반복 실패와 비용 | 실패 사례 초안과 비용 출처. 앞 작업이 진행 중이면 건너뛴다. |
| 월요일 09:00 | 주간 종합 | 최근 100개 커밋과 보고 후보 최대 3건. 검토 후 한 건만 고른다. |
| 화요일 02:00 조사 뒤 | 미사용 코드 | 사용처를 독립적으로 조사한다. 삭제하지 않는다. |
| 수요일 02:00 조사 뒤 | 시험·CI | 기존 실행 자료로 가장 오래 걸린 경로를 찾는다. |
| 금요일 09:00 | PR·이슈 | 20건과 댓글 초안 3개만 미리 본다. 게시하거나 닫지 않는다. |
| 필요할 때 | 앱 성능 | 수동으로 시작한다. P1 전에는 사람이 1~2시간 간격으로 이어 간다. |
| 변경 전후 | 같은 입력으로 효과 재측정 | 선별 시험 후 병합 전에 단독으로 전체 검증을 한다. 결과와 미확인 범위를 PR에 남긴다. |

웹 설정에서 `일시적 실패 후 자동 재시도`를 확인한다. `PR 피드백 자동 전달`이 보이면 함께 확인한다(`app/apps/web/src/components/settings/sections-core.tsx:169`, `app/apps/web/src/lib/i18n/messages/ko-settings.ts:216`). 두 설정을 켜도 개선안을 자동으로 실행하지 않는다.

예약 점검에는 읽기 전용 봇을 쓴다. 일반 자동화의 이슈 분류는 댓글 작성 기본값이 켜져 있다(`server-rs/crates/af-desk-server/src/automation_engine.rs:1737`). 미리보기는 `comment=false`, `closeRejected=false`, `autoStart=false`를 모두 확인할 때만 한다. 확인할 수 없으면 저장된 목록만 읽는다.
