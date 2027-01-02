---
status: accepted
date: 2026-11-29
scope: agentflow-desk (server-rs, desk-gpui, desk-protocol)
---

# ADR-0009: 무턴 실시간 모델 탐색, 워크플로우·단계별 모델 라우팅, 역할 프롬프트 주입, 스케줄 캘린더 및 빈 워크스페이스 상태

**결정 한 줄:** 모델 목록은 코드에 적지 않고 CLI에 물어서 얻는다. 단계별 모델은 서버와 앱이 같은 규칙으로 고른다. 역할 안내는 CLI를 부를 때만 붙이고 DB에는 사용자가 쓴 글만 남긴다. 반복 실행은 놓친 일정을 몰아서 돌리지 않는다. 프로젝트를 지워도 디스크의 파일은 그대로 둔다.

> 함수별 구현 설명은 2027-01-01에 덜어 냈다. 전문은 `git show da6736179f:docs/adr/0009-live-model-discovery-role-prompts-and-schedule-calendar.md`로 본다.

## 1. 무턴(Zero-Turn) 실시간 모델 탐색

**까닭:** 프로바이더는 모델과 노력 수준을 자주 더한다. 코드에 목록을 적으면 새 모델이 늦게 보인다. 모델을 부르며 확인하면 돈이 든다.

**규칙**

- 모델 탐색은 유료 턴을 만들지 않는다. `claude`는 `initialize` 제어 요청, `codex`는 `app-server`의 `model/list`, `agy`는 프롬프트 없는 `agy acp --stdio --process-per-session`, `grok`은 `grok models`로 묻는다. 응답을 읽는 코드는 `providers/claude.rs`, `providers/codex.rs`, `providers/agy.rs`, `providers/grok.rs`에 있다.
- `agy`의 ACP 조회는 지울 수 있는 보완(Class B)이다. 실패하거나 `AFDESK_B_OFF=1`이면 `agy models`로 묻는다. `agy models`의 답에는 노력 수준이 없어 그 칸을 비워 둔다. 지어내지 않는다. `agy models`가 모델과 모델별 사고 강도를 스스로 내면 ACP 조회를 지운다(`server-rs/crates/af-desk-server/src/providers/agy_model_discovery.rs`의 `UNSHIP_TRIGGER`).
- 서버와 앱에 모델이나 노력 수준의 허용 목록을 두지 않는다. 처음 보는 노력 수준도 받은 글자 그대로 보인다. 실행할 때는 안전한 글자만 있는지 검사한다(`is_safe_effort_token`).
- `GET /api/snapshot`은 CLI를 기다리지 않는다. 저장된 목록을 바로 돌려주고 뒤에서 새로 고친다.
- CLI 파일의 크기나 수정 시각, 쓰고 있는 `agy` 홈이 바뀌면 저장된 목록을 버리고 다시 묻는다.
- 잠깐의 오류로 이미 확인한 목록을 비우지 않는다.
- `agy`는 `agy acp --stdio --process-per-session`으로 실행한다. `-p`나 `--print`를 쓰지 않는다. 모델과 사고 강도는 ACP 설정으로 보낸다.
- `codex exec`와 재개에는 `--skip-git-repo-check`를 붙인다. Git 저장소가 아닌 폴더에서도 대화가 되어야 한다.

| 값 | 기준 | 위치 |
|---|---|---|
| 목록 유효 시간 | 15분 | `model_discovery.rs`의 `MODEL_CACHE_TTL` |
| 실패 뒤 다시 묻기까지 | 60초 | `FAILED_RETRY_COOLDOWN` |
| 한 번 묻는 시간 상한 | 12초 | `DISCOVERY_TIMEOUT` |
| 뒤에서 새로 고치는 주기 | 30분 | `server.rs`의 `refresh_stale_providers` 호출 |
| 시험에서 끄기 | `AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1` | `model_discovery.rs` |

## 2. 워크플로우 및 단계별 모델 라우팅

**까닭:** 서버와 앱이 다른 규칙으로 모델을 고르면, 화면에 보인 모델과 실행된 모델이 달라진다.

**규칙**

- 우선순위는 `workflowDefault.steps[stepId] > workflowDefault > fallbackProvider`다.
- 설정은 `settings.af.workflowDefaults[<flowKey>]`에 둔다. 키는 서버와 앱이 같은 이름의 `normalize_workflow_default_key`로 다듬는다.
- 단계에서 프로바이더를 바꾸면 이전 프로바이더의 `model`과 `effort`를 물려받지 않는다.
- 같은 입력이면 서버의 `resolve_workflow_models`(`session_runner.rs`)와 앱의 `resolve_effective_step_model_with_registry`(`features/workflows/af_workflow_codec.rs`)가 같은 결과를 낸다. 한쪽만 바꾸지 않는다.
- 내장 흐름을 복제하면 모델 설정도 함께 복제한다.
- 실행 중인 `af` 작업은 바뀌지 않는다. 바꾼 설정은 다음 작업부터 쓴다.

## 3. PM 및 홈 오케스트레이터 역할 프롬프트 주입

**까닭:** 역할을 알려 주지 않으면 모델이 자기 일을 모른다. 역할 글을 사용자 메시지에 섞어 저장하면 대화 기록이 더러워진다.

**규칙**

- `build_role_system_prompt`(`session_runner.rs`)가 `pm`과 `orchestrator`의 역할 글을 만든다. `agent`에는 넣지 않는다.
- 등록된 모든 프로바이더에 같은 역할을 전한다.
- 넣는 길은 서술자의 `InstructionChannel`이 정한다. `claude`와 `grok`은 매 턴 시스템 프롬프트로 넣는다. `codex`와 `agy`는 첫 턴의 앞에만 붙이고 재개 턴에는 다시 붙이지 않는다. 호스트가 프로바이더 이름으로 가르지 않는다.
- DB의 `items`에는 사용자가 쓴 글만 저장한다.

턴마다 보내는 내용의 층은 [`ADR-0015`](0015-prompt-cache-and-context.md)가 정한다.

## 4. 스케줄 캘린더와 루틴 스케줄러

**까닭:** 서버가 꺼져 있던 동안의 일정을 한꺼번에 돌리면 같은 일이 여러 번 실행되고 비용이 든다.

**규칙**

- `host_boot_hold`·`settings.automations.enabled=false` 중이거나 루틴 또는 봇이 멈춰 있으면 실행을 만들지 않는다(`server-rs/crates/af-desk-server/src/schedule.rs:4154`는 `project_paused: false` 고정). *(전역 E-Stop은 `#5237` / `ADR-0035 §11`으로 폐기 결정됐으나 PR 3 이행 전까지 기존 차단을 유지하며 먼저 제거하지 않는다.)*
- 같은 `(봇, 루틴)`이 실행 중이면 겹쳐 실행하지 않는다.
- 기본 정책 `skip`은 90초 안의 최신 일정만 실행하고 오래된 일정은 건너뛴다. `run_once`는 최신 1건, `catch_up`은 최대 5건을 보충한다. `run_once_on_wake`는 깨어난 뒤 한 번 실행한다.
- `tzOffsetMinutes`는 동쪽이 양수인 분 단위다. 서울은 `540`이다.
- cron 해석은 외부 크레이트 없이 `server-rs/crates/af-desk-server/src/schedule.rs`의 `ParsedCron`이 한다.
- 앱은 늦게 온 달력 응답으로 새 화면을 덮지 않는다(`should_apply_calendar_response`).

| 값 | 기준 (`server-rs/crates/af-desk-server/src/schedule.rs`) |
|---|---|
| 확인 주기 | 30초 |
| 달력 조회 구간 | 기본 7일, 최대 62일 |
| 루틴당 계산하는 일정 수 | 500개 |
| 시험에서 끄기 | `AFDESK_DISABLE_ROUTINE_SCHEDULER=1` |

## 5. 비파괴적 제거와 빈 워크스페이스 상태 (`WorkspaceEmpty`)

**까닭:** 목록에서 지우면 파일도 지워지는지 사용자가 걱정한다. 지운 뒤에 빈 초안이 저절로 생기면 지워지지 않은 것처럼 보인다.

**규칙**

- 프로젝트 제거와 대화 삭제는 사용자의 파일이나 Git 작업 폴더를 지우지 않는다. 확인 창이 이 사실을 알린다(`experiments/desk-gpui/crates/desk-gpui/src/main.rs`의 `build_delete_confirm_copy`).
- 쓰고 있는 프로젝트나 마지막 대화를 지우면 빈 초안을 만들지 않고 `CenterMode::WorkspaceEmpty`로 간다. 열어 둔 Diff 패널은 그대로 둔다.
- 사용자가 다른 화면에 있으면 화면을 바꾸지 않고 안쪽 참조만 정리한다.
- 프로젝트를 고르지 않은 상태에서는 오류 대신 안내 한 줄만 보인다.

## 6. 확인 기준

- 구현과 리뷰는 `ADR-0001`, `ADR-0003`, `ADR-0005`, `ADR-0008`을 함께 지킨다.
- 서버와 앱이 함께 쓰는 세 계약(모델 목록 형식, 단계별 모델 규칙, 달력 요청과 응답)은 양쪽 시험과 함께 바꾼다.
