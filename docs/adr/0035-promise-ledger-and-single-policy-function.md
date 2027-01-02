# ADR-0035: 약속 원장과 단일 정책 함수 — "시험은 통과인데 실사용에서는 안 된다"의 반복을 끊는다

- **상태**: 채택 (Accepted) — 소유자 결정 2026-12-09 ([#649](https://github.com/chonamdoo/agentflow-desk/issues/649), §8). 정책 함수, 효과 여정, 완료 보고, 변이 시험은 모두 구현됐다. **2027-01-02 개정([#5237](https://github.com/chonamdoo/agentflow-desk/issues/5237), §11)**: 전역 E-Stop(`desk_flags.estop`, `POST /api/bots/estop`)을 전면 폐기하고 독립 안전장치와 단조 세대 무효화만 유지한다(5-PR 단계 전환)
- **날짜**: 2026-12-09
- **기준 커밋**: `origin/main@9c0342210` (작업 브랜치 `be5fefa0`은 여기에 ADR-0034 문서만 더한 것이며 서버 코드는 같다)
- **적용 범위**: `server-rs/crates/af-desk-server/src`의 프로바이더 실행 지점 전부, `server-rs/crates/af-journey-runner`, `docs/qa/desk-feature-map.md`, `design/model/src/bin/policy_model.rs`, `tools/check-adr-ci.sh`. 이 ADR은 제품 코드를 고치지 않는다. 새 제품 기능도 설계하지 않는다. 정본 `design/SPEC/CONTRACTS.md`는 소유자 결정 뒤 §4.4대로 개정했다.
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md), [`ADR-0027`](0027-desk-capability-flags-and-fail-closed-gate.md), [`ADR-0029`](0029-end-to-end-wiring-gates.md), [`ADR-0033`](0033-agent-shapes-measurement-first-adoption.md), [`ADR-0034`](0034-role-session-task-and-swarm-delegation.md)

**결정 한 줄:** 완료의 기준을 "작업 목록을 다 했다"에서 "약속 원장의 각 줄이 실제 서버를 띄운 효과 여정으로 통과했다"로 바꾸고, 정지·프로바이더 끄기·모델 해석·권한 축소를 실행 종류와 무관한 순수 함수 하나(`effective_policy`)로 합친다. 연결되지 않은 화면과 설정은 숨긴다. 코드와 저장 값은 지우지 않고, 효과 여정이 통과하면 다시 켠다(소유자 결정 3).

이 문서에서 사실로 쓴 것은 이 세션에서 직접 확인한 `파일:라인`, 커밋, 실행 출력뿐이다. 확인하지 못한 것은 `[미확인]`으로 표시했다. **§1~§3, §5, §6.3, §6.4, §9는 2026-12-09의 기록이다.** 그 안의 "지금", 파일 위치, 판정은 그날 값이다. 지금 상태의 정본은 기능 지도(`docs/qa/desk-feature-map.md`) §10과 `CONTRACTS.md` §28·§30이다. §5의 줄에 "지금:"이라고 적은 것만 2027-01-01에 다시 확인했다.

---

## 1. 재현 — 안전·권한 결함 5건의 실패 여정

`af-journey-runner`의 `T0_fake` 단계로 작성했다. 실제 `af-desk-server` 프로세스를 띄우고 가짜 프로바이더 CLI를 쓴다. 유료 모델 호출은 0건이다. 여정은 "지켜져야 할 약속"을 적은 것이어서 그날은 실패했다. 고친 뒤 빨간 목록은 비었고 폴더도 없다. 같은 약속은 `tests/journeys/regression/`의 여정이 지킨다.

실행 명령(여정마다):

```sh
cargo build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server -p af-journey-runner
server-rs/target/debug/af-journey-runner run --tier fake --only tests/journeys-redlist/<파일>; echo "exit=$?"
```

| 여정 (`tests/journeys-redlist/`) | 약속 | 실제 출력 (종료 코드 1) |
|---|---|---|
| `x01-workflow-reject-must-not-advance` | 봇 워크플로 승인 단계를 소유자가 거절하면 다음 단계로 가지 않는다 | `ERROR: db 'workflow_step_executions' expected <= 0, got 1` — 거절(`{"approved":false}`)한 단계가 `succeeded`로 기록됐다 |
| `x02-estop-must-block-automation-run` | 전체 정지 중에는 자동화가 실행되지 않는다 | `ERROR: x2-run-under-estop: status 200 != 403 ({... "status":"started"})` |
| `x03-provider-off-must-block-automation` | 설정에서 끈 프로바이더는 자동화에서도 호출되지 않는다 | `ERROR: x3-run-disabled-provider: status 200 != 409 ({... "status":"started"})` |
| `x04-bot-provider-off-must-not-fallback` | 봇의 프로바이더가 꺼져 있으면 다른 프로바이더로 바꿔 실행하지 않는다 | `ERROR: x4-bot-turn: bot terminal status 'done' != 'failed'` |
| `x05-agent-config-must-not-write-git-dir` | 설정 파일 쓰기 API로 프로젝트의 `.git` 내부를 덮어쓸 수 없다 | `ERROR: x5-put-git-config: status 200 != 403 ({"backupPath":null,"ok":true,...})` |

상태 코드만으로는 피해가 실제로 일어났는지 알 수 없어서, 결함 동작 자체를 단언하는 확인 여정 4개를 따로 돌렸다. 넷 다 종료 코드 0이다(저장소에는 넣지 않았다).

| 확인한 효과 | 단언 |
|---|---|
| 전체 정지 중 자동화가 프로바이더를 호출하고, 요청 본문의 `approvedAutonomy:"full"`이 그대로 세션 권한이 된다 | 가짜 CLI 호출 1번 기록(`promptContains`), `sessions`에 `autonomy='full'` 1행 |
| 전체 정지 중 일반 작업 세션도 프로바이더를 호출한다 | 가짜 CLI 호출 2번 기록 |
| 꺼진 `codex`가 자동화에서 호출된다 | 가짜 CLI `provider=codex` 호출 기록 |
| `codex` 봇이 `claude`로 실행된다 | 가짜 CLI `provider=claude` 호출 기록 |
| `.git/config`가 실제로 바뀐다 | 파일에 표식 문자열 존재 |

원인 위치:

- X01: `server-rs/crates/af-desk-db-bots/src/bot_workflows.rs:1101-1141`. 본문 내용과 무관하게 `:1126`에서 단계를 `succeeded`로 기록한다. 웹은 `app/apps/web/src/components/bots/workflow-builder.tsx:331`에서 `{ approved }`를 보낸다.
- X02: `server-rs/crates/af-desk-server/src/session_runner.rs:6214-6215`. 정지 확인이 PM·오케스트레이터 역할에만 걸려 있다. `automation_engine.rs`에는 정지 확인이 없다.
- X03: `server-rs/crates/af-desk-server/src/automation_engine.rs:1042-1046`, `:1215`. `action.provider`를 그대로 쓴다.
- X04: `server-rs/crates/af-desk-server/src/bot_chat_runner.rs:879-903`. 꺼진 프로바이더면 `auto_fallback_ids()`의 첫 프로바이더로 바꾸고 모델·계정 지정을 버린다.
- X05: `server-rs/crates/af-desk-server/src/features/read_api/system_fs.rs:53`. 금지 디렉터리 목록이 `[".agent-flow", ".ssh", ".aws"]`이고 `.git`이 없다. 쓰기 경로는 `routes_batch2/network_mobile_config.rs:535` 이하다.

재현하다가 확인한 도구의 한계(검증 구조의 입력이다):

- 그날 가짜 CLI는 가장 위험한 실행 인자를 기록하지 않았다(지금은 기록한다). `af-journey-runner/src/fake_cli.rs:602`는 `--tools`, `--permission-mode`, `--allowedTools`만 기록하고, 전체 우회 인자(`providers/claude.rs:924`, `providers/codex.rs:278`)는 버린다.
- 러너에는 "호출이 없어야 한다"는 단언과 모바일 권한 범위로 요청하는 행위자가 없다. 그래서 모바일 표준 권한으로 자동화를 만들 수 있는 문제(`auth.rs:1012` 거부 목록에 자동화 경로 없음)는 여정으로 재현하지 못했다.
- 기존 여정 21개를 같은 방법으로 돌리면 20개 통과, 1개 실패다(`feature/j07-decision-cards`, `'/ownerCards/0/optionsJson' missing 'file_line'`, 두 번 실행해 같은 결과). CI가 여정을 실행하지 않아서 아무도 보지 못한 실패다.

## 2. 부검 — 왜 통과했는가

| # | 도입 | 같이 들어온 시험 | 그 시험의 상태 | 정본의 약속 |
|---|---|---|---|---|
| X01 | `2d6b82f31`, PR #530 (생성 1시간 56분 뒤 작성자 병합, GitHub 리뷰 0건) | `tests/bot_workflows_g11_g39_e2e.rs:404` — `approved: true`만 단언 | `tools/ci-unrun-tests-pending.txt:77` (CI 미실행) | `CONTRACTS.md`에 `ask_owner`·핸드오프 경로 언급 0건, 기능 지도 0행 |
| X02 | 엔진 `a778e2639`·`2887ee44d`, PR #491·#498. 정지 조건 `d144ea864`, PR #608 (파일 131개, +32,467줄, 생성 16분 뒤 병합, 리뷰 0건) | `tests/automations_engine_g05_g59_e2e.rs` — 정지 관련 단언 0건 | 같은 목록 `:59` (CI 미실행) | `CONTRACTS.md:1392`이 정지 범위를 봇 영역으로 한정. 자동화는 `:1416` 기동 보류 목록에만 등장 |
| X03 | 위와 같은 PR #491·#498 | 위와 같음 — 프로바이더 끄기 단언 0건 | CI 미실행 | `providers.disabled` 정의 0건 |
| X04 | `056ea83ae`(PR 없음), `524a71f36`(PR 없음), `89af2b39b` PR #585 | 여정 J08이 교차 프로바이더 폴백을 기본 동작으로 전제 | 여정은 CI 미실행 | 당시에는 의도된 동작이다. "자동 폴백 없음"은 이번에 내린 결정이다 |
| X05 | `1dfd24cf6` (PR 없음, `main`에 직접 병합) | `tests/security_fs_cors_repairing.rs`, `tests/agent_config_unified_api.rs` — `.git` 단언 0건 | 같은 목록 `:151`, `:55` (CI 미실행) | `agent-config` 언급 0건 |

배경 사실:

- GitHub의 주 CI(`ADR Development Guide CI`)가 마지막으로 성공한 것은 2026-12-06 04:24 UTC, `e0c43d8d0`이다. 그 뒤 실행은 결제 한도 때문에 시작조차 되지 않았다(작업 단계 0개, 주석: "The job was not started because recent account payments have failed or your spending limit needs to be increased"). 그 뒤 `main`에 커밋 1,527개, PR 병합 316건이 들어갔다. PR #608 본문에도 "GitHub Actions disabled until January ... verified locally"라고 적혀 있다.
- `main`은 보호되지 않는다(`branches/main/protection` → 404 "Branch not protected").
- `af-desk-server` 통합 시험 파일 145개 중 129개가 CI 미실행 목록에 있다. CI는 여정 러너를 빌드하고 단위 시험만 돌린다(`tools/check-adr-ci.sh:146,151`). 여정 자체를 실행하는 줄은 없다.
- `tools/g1-wiring-pending.txt`, `g2-contract-pending.txt`, `g3-settings-pending.txt`, `g5-release-pending.txt`는 0줄이다. `tools/g3-settings-registry.json`에 등록된 설정 키는 26개이고, 소비자가 없는 `prFeedback`은 등록 자체가 안 되어 있다.

공통 탈출 경로 세 가지:

1. **약속이 어디에도 적혀 있지 않다.** 다섯 중 네 기능이 정본과 기능 지도에 줄이 없다. 게이트는 목록에 있는 것만 검사하므로 "보류 0줄"은 검사할 것이 없었다는 뜻이다.
2. **검사가 실행되지 않았고, 통과 보고는 자기 신고다.** 동반 시험은 CI 미실행 목록에 있고, 호스팅 CI는 멈춰 있으며, PR 본문의 "PASS"는 작성한 에이전트가 쓴 글이다. 저장소 규칙("자기 신고는 완료가 아니다")을 제품에는 적용하고 개발 과정에는 적용하지 않았다.
3. **시험이 허용 경로만 보고, 가짜는 위험한 결과를 보지 못한다.** 승인은 `true`만, 정지·끄기·거부는 단언이 없다. 가짜 CLI는 전체 우회 인자를 기록하지 않는다.

이 셋 밑에 설계 원인이 하나 있다. 정지·프로바이더·모델·권한 판정이 실행 종류마다 따로 구현되어 있어서, 새 실행 종류(자동화, 워크플로)는 아무 판정도 거치지 않은 채 태어난다.

## 3. 합격 기준 — 설계 전에 등록한다

| 지표 | 측정 명령 | 2026-12-09 값 | 옳다고 볼 값 | 틀렸다고 볼 값 |
|---|---|---|---|---|
| 빨간 목록 개수 | `ls tests/journeys-redlist/*.journey.json \| wc -l`, 각 파일의 러너 종료 코드 | 6개(§1의 5개와 §9의 QA 1개), 전부 종료 코드 1 | §7의 5~8번 PR과 QA 수정 뒤 0개(전부 `tests/journeys/regression/`으로 옮겨 종료 코드 0) | 하나라도 정책 모듈 밖에 실행 종류별 예외 코드를 넣어야만 통과 |
| 정책 모델 | `cargo run --release --manifest-path design/model/Cargo.toml --bin policy_model; echo rc=$?` | 입력 75,497,522개, 반례 0, 변이 22/22, `rc=0` | 코드 배선 뒤에도 같은 출력 | 실제 규칙을 표현하려고 성질을 지우거나 실행 종류 예외를 모델에 넣어야 함 |
| 변이 생존율 | §6.4의 스크립트: 기존 안전 가드 8곳을 하나씩 무력화하고 여정 전체 실행 | 8개 중 8개 생존(100%) | 8개 중 1개 이하, 정책 모듈의 거부 분기 전체로 넓힌 뒤 10% 이하 | 효과 여정을 붙인 뒤에도 8개 중 3개 이상 생존 |
| 독립 실행 기록 | 병합 커밋마다 도구가 만든 완료 보고(§6.5) 또는 호스팅 CI의 성공 기록 | 2026-12-06 이후 0건 | `main` 병합의 100% | 보고 없이 병합된 커밋 1건 이상 |
| CI 미실행 시험 | `wc -l < tools/ci-unrun-tests-pending.txt` | 213줄 | 안전 표시가 붙은 시험 0줄, 전체는 줄어들기만 함 | 줄 수 증가 |
| `af` 능력 불일치 | §6.3의 계약 시험 | 3건 — Desk가 `afdesk/5`·`6`·`8`을 요구하는데 실제 `af`는 `afdesk/1`~`4`만 준다 | 0건(필요 능력이 없으면 화면이 숨겨짐) | 고정 바이너리가 주지 않는 능력을 화면이 약속 |
| 실사용 실패 | 주 1회 소유자 점검표(§6.6) | 결측 — 실사용 기록이 없다. 0건이 아니다 | 원장이 통과라고 한 줄이 실사용에서 실패한 횟수 0, 4주 연속 | 1건 이상. 그 줄은 빨간 목록으로 내리고 여정이 무엇을 놓쳤는지 기록 |

마지막 줄이 이 설계 전체의 반증 조건이다. 원장이 초록인데 소유자가 써 보니 안 되는 일이 다시 생기면 이 설계는 틀린 것이다.

## 4. 불변식과 단일 정책 함수

### 4.1 불변식 10개

| 이름 | 내용 | 2026-12-09에 깨지던 곳 |
|---|---|---|
| P1 | 정지가 걸린 범위에서는 어떤 실행 종류도 시작하지 않는다. 전체 정지는 돌던 Desk 실행을 끊되 코딩 `af` run에 묶인 것에는 신호를 보내지 않는다 *(2027-01-02 `#5237` 개정: 전역 E-Stop은 폐기하고 `host_boot_hold`·`scope_paused`·`project_paused`·`settings.automations.enabled` 및 개별 봇/대화/작업 중지만 유지 — §11)* | X02, 일반 세션 |
| P2 | 유효 권한은 모든 층의 상한 이하이고, 입력을 좁히면 결과가 넓어지지 않는다 | — |
| P3 | 꺼진 프로바이더는 호출되지 않는다 | X03 |
| P4 | 실행되는 (경유 프로바이더, 모델, 계정)은 소유자 허용 목록 안에 있다 | 허용 목록이 없다 |
| P5 | 요청한 (경유 프로바이더, 모델)을 다른 것으로 바꿔 실행하지 않는다. 안 되면 거부한다 | X04 |
| P6 | 무인 실행은 무인 상한 이하이고, 승인 질문은 거절로 닫히며, 권한 승격은 소유자 승인 기록으로만 생긴다 | 요청 본문의 `approvedAutonomy` |
| P7 | 사람이 거절한 단계는 다음 단계로 진행하지 않는다 | X01 |
| P8 | 보호 경로(`.git`, `.agent-flow`, 자격 증명)에 쓰는 요청은 시작하지 않는다 | X05 |
| P9 | 프로바이더 자체 오케스트레이터는 블랙박스 노드다. 전체 우회 권한을 갖지 못하고, 저장소 변경의 완료는 `run.done`으로만 판정한다 | 오케스트레이터 모델을 일반 모델로 취급 `[미확인]` |
| P10 | 하네스 보완(Class B)의 삭제는 적합성 시험 통과, 이득 없음 측정, 사람 승인이 모두 있을 때만 한다 | — |

소유자가 정한 세 결정은 P9(블랙박스 노드), P4·P5(허용 목록 안에서 자유, 자동 폴백 없음), P10(적합성 시험과 측정 뒤 삭제)에 들어 있다.

### 4.2 함수 네 개와 결정표

프로바이더 프로세스를 띄우는 모든 지점은 `effective_policy` 하나만 부른다. 이 함수는 아래 네 함수를 정해진 순서로 부른다. 넷 다 입력만 읽는 순수 함수이고, 실행 종류(세션, 봇 턴, 방, 루틴, 자동화, 워크플로 단계, 역할 턴, 공장, 블랙박스 노드)를 조건으로 쓰지 않는다.

| 순서 | 함수 | 입력 | 거부 사유 | 2026-12-09에 흩어져 있던 구현 |
|---|---|---|---|---|
| 1 | `stop_decision` | 기동 보류, 전체 정지, 범위 일시정지, 프로젝트 일시정지 | `host_boot_hold`, `estop_active`, `scope_paused`, `project_paused` | `desk_flags.estop`, 설정의 `automations.enabled`, 공장 정지 스위치 — 세 곳이 서로 다른 실행 종류만 막는다 |
| 2 | `provider_decision` | 요청한 경유 프로바이더, 꺼진 목록 | `provider_disabled` | 봇은 폴백, 자동화는 무시 |
| 3 | `resolve_model` | 요청 (경유 프로바이더, 모델, 계정), 소유자 허용 목록, 소유자가 미리 적어 둔 예비 계정 | `model_not_allowed`, `account_unavailable` | 실행 종류마다 다른 기본값과 대체 규칙 |
| 4 | `effective_autonomy` | 요청 권한, 소유자 상한, 무인 상한, 형태 상한, 부모 상한, 승격 출처, 유인 여부 | 거부 없음. 최솟값으로 좁힌다 | 세션·봇·자동화가 각자 계산 |

권한 결정표(위에서 아래로 적용, 모두 "더 작은 쪽"):

| 층 | 규칙 |
|---|---|
| 호출 인자 | 요청 권한과 형태 상한 중 작은 값. 인자는 좁히기만 한다 |
| 소유자 | 소유자 상한 이하 |
| 부모 | 부모 실행의 권한 이하 |
| 무인 | 사람이 지켜보지 않으면 무인 상한 이하, 승인 질문은 거절 |
| 승격 출처 | 소유자 승인 기록이 없으면 "물어보고 실행" 이하. 요청 본문, 모바일 표준 권한, 봇·세션 토큰은 승격 출처가 아니다 |
| 블랙박스 | 블랙박스 노드는 "작업 폴더 자동 편집" 이하 |

정지 중인 것을 어떻게 다루는지는 계약을 그대로 따른다. Desk가 띄운 턴은 끊고, 진행 중인 코딩 `af` run에는 중단 신호를 보내지 않는다(`CONTRACTS.md:1392`).

해석 두 가지(되돌릴 수 있어서 내가 정했다):

- 프로바이더 끄기는 경유 런타임 기준이다. `claude`를 꺼도 `agy`를 경유한 같은 계열 모델은 허용 목록의 다른 쌍이므로 별도로 지워야 한다. 화면은 쌍 단위로 보여 준다.
- 같은 프로바이더·같은 모델 안에서의 예비 계정 전환은 폴백이 아니다. 소유자가 순서를 미리 적어 두었고 그 계정이 허용 목록에 있을 때만 한다(`CONTRACTS.md` §26.7의 기존 모델과 일치).

### 4.3 모델 검사 결과

`design/model/src/bin/policy_model.rs`를 추가했다. 결정 함수를 입력 전수로 검사하고, 규칙 하나씩을 틀리게 바꾼 변이 22개가 각각 지정한 성질에서만 반례를 내는지 확인한다.

```
설계(effective_policy)  입력   75497522  반례 0
변이 검출: 22 / 22
성질별 반례가 나온 변이가 있는 성질: 10 / 10
결과: 기대대로
```

종료 코드 0. 전체 출력은 `design/model/policy_output.txt`다. `check_model_drift --strict`도 통과한다(`OK policy_model (sync_commit=9c0342210, files=5, symbols=5)`).

변이 중 일곱 개는 2026-12-09 코드의 실제 동작과 같은 종류다: `estop_role_only`(X02의 원인), `automation_skips_stop`, `provider_fallback`(X04), `automation_skips_provider_off`(X03), `weak_grant_accepted`(요청 본문 승격), `reject_advances`(X01), `protected_open`(X05). 모델은 이 동작들을 모두 반례로 잡는다. 소유자 결정 1 뒤에 돌던 실행의 처리를 모델에 더했다: 전체 정지가 봇 턴만 끊는 변이(`sweep_bot_only`)와 코딩 `af` run에 묶인 실행에 신호를 보내는 변이(`sweep_signals_af`)가 둘 다 `P1`에서 반례를 낸다. `abort_model`과 `gates_model`은 고치지 않았고 다시 돌려 둘 다 "기대대로", 종료 코드 0이다.

### 4.4 정본 개정 (2026-12-09, 소유자 결정 1 뒤)

`IMPLEMENTER-GUIDE §8`의 순서(모델 → 정본 → 코드)에 따라 모델을 먼저 넓히고 `design/SPEC/CONTRACTS.md`를 고쳤다. 코드는 그 뒤 §7의 PR에서 고쳤다.

- §26.3: 전체 정지의 범위를 "Desk 봇 도메인"에서 "Desk 서버가 시작하는 모든 실행"으로 넓혔다. 새 시작은 누가 시작했든 `estop_active`로 거부한다. 코딩 `af` run 비침범, 해제 권한, 재기동 내구화는 그대로다.
- §30(신설): 실행 지점의 닫힌 집합, `effective_policy`의 판정 순서와 거부 코드, 정지와 돌던 실행의 처리, 프로바이더 끄기, 허용 목록 (경유 프로바이더, 모델, 계정), 대체 금지, 권한 층과 승격 출처, 블랙박스 노드, 워크플로 거절, 보호 경로, 자동화.
- 거부 코드는 서버에 이미 있는 이름에 맞췄다: `estop_active`(403, `routes_batch3/bot_workflows.rs:159`), `host_boot_hold`(409, `CONTRACTS.md:743`), `provider_disabled`(409, `bot_chat_runner.rs:7247`), 설정 파일 쓰기의 `forbidden_file`(`features/read_api/system_fs.rs:567`). 새 이름은 `scope_paused`, `project_paused`, `model_not_allowed`, `protected_path`다.
- §26.7과의 충돌 하나를 정리했다. 같은 계정 안 모델 강등(`autoDowngradeModelOnLimit`, 기본 꺼짐)은 "자동 폴백 없음"과 어긋나므로 `false`로 고정하고 켜는 화면을 숨긴다(§30.4). 되돌릴 수 있는 결정이라 내가 정했다. 다시 열려면 모델에 사전 선언 강등을 넣고 반례 0을 보인 뒤 §30.4를 고친다.
- 변경 기록은 `CONTRACTS.md`의 "변경 기록" 맨 위와 `design/DESIGN.md`의 "7판 뒤의 변경" 표에 있다.
- 확인 완료(6번 PR, 기준 `origin/main` `f95c0a9ab`): 프로바이더가 요청 모델을 거부했을 때 다른 모델로 다시 부르던 경로와 고정 모델을 임의로 지우던 경로를 모두 확인하고 실행 경로에서 제거했다(`session_runner.rs:5737,7010` `sanitize_stale_pinned_model` 및 `:7358` `resolve_codex_unsupported_model_fallback`·`unsupported_model` 기본 모델 재시도, `bot_chat_runner.rs:896` `auto_fallback_ids`·`:2564` `sanitize_stale_pinned_model`·`:5421` `resolve_codex_unsupported_model_fallback` 및 `unsupported_model` 기본 모델 재시도, `room_runner.rs:2216` `resolve_codex_unsupported_model_fallback`·`:2579,3266` `sanitize_stale_pinned_model`, `routes_batch3/mod.rs:739` `sanitize_stale_pinned_model`, `model_discovery.rs:995,1019` 정의 삭제). §30.4의 "대체 금지"에 따라 거부를 그대로 실패로 닫는다.

## 5. 연결되지 않은 항목의 판정

판정은 셋이다.

- **연결**: 정책 불변식이 요구하거나 서버 기능이 이미 있어서 호출만 고치면 된다.
- **숨김**: 화면에서 능력 표지(ADR-0027, `CONTRACTS.md` §28)로 가린다. 코드와 저장 값은 지우지 않는다. 원장에 `hidden` 줄을 남기고, 그 줄의 효과 여정이 통과하면 표지를 켜서 되돌린다.
- **보류**: 화면이 없어 숨길 것이 없다. 이번에는 건드리지 않는다.

소유자 결정 3에 따라 기능이나 화면의 코드를 지우는 판정은 두지 않는다. 처음 판정에서 삭제나 제거이던 줄은 아래에서 숨김이나 보류로 바꿨다. 정책 불변식이 요구하는 동작 변경(P5의 대체 금지 등)은 삭제가 아니라 연결이다.

### 5.1 이 세션에서 확인한 항목

| 항목 | 근거 (2026-12-09) | 판정 |
|---|---|---|
| 워크플로 승인 거절이 진행됨 | X01 | 연결 (P7) |
| 워크플로의 AI·검토·위임 단계 | 핸드오프를 소비하는 실행기가 없다. `workflow_handoffs`를 읽는 서버 코드는 `host_adopt.rs:1480-1482`, `:1972-1974`(만료·복원 점검)뿐 | 숨김 — 빌더에서 세 단계 종류를 가린다. 지금: 연결됨 (`bots.workflow_handoff_steps`) |
| 워크플로의 트리거·스킬 지정 | `server-rs/crates/af-desk-db-bots/src/bot_workflows.rs:895-907`에서 저장, `:250`에서 되읽기만 | 숨김. 지금: 연결됨 (`bots.workflow_triggers_skills`) |
| 자동화가 정지·프로바이더 끄기를 무시 | X02, X03 | 연결 (P1, P3) |
| 자동화의 요청 본문 권한 승격 | `af-desk-db/src/write.rs:1434`, `automation_engine.rs:1215`, 확인 여정 | 연결 (P6). 그때까지 서버가 이 필드를 무시 |
| 자동화에 모델이 전달되지 않음 | `automation_engine.rs:1221`의 `None` | 연결 (`resolve_model` 경유) |
| 자동화 가드 `maxConcurrent`·`maxPerDay`·`quietHours` | `automation_engine.rs:145-147`에 기본값만 있고 집행 코드 0건 | 숨김 (`overlapPolicy`만 보임). 지금: 연결됨 (`automations.extended_guards`) |
| 자동화 가드 `catchUp` | 서버 참조 0건, 웹 `components/automations/guards-editor.tsx`에만 존재 | 숨김. 지금: 위 줄과 같은 표지로 연결됨 |
| 봇의 무단 프로바이더 대체 | X04 | 연결 (P5) — 대체하던 자리에서 정책 함수의 거부를 따른다 |
| 봇 하위 에이전트 기본값이 자동·대체 허용 | `af-desk-db/src/read_bots.rs:234-255` | 기본값을 끔으로 (P5) |
| 봇 브라우저 능력 토글이 저장되지 않음 | 웹 `components/bots/bot-workspace.tsx:1419-1422`, 실제 경로 `routes_batch3/bots_platform.rs:6116` | 연결 — 웹이 실제 경로를 부르게 한다 |
| 역할 이름 키워드로 도구 범위를 추론 | `bot_chat_runner.rs:88-151` | 보류 — 추론한 범위도 §4.2의 권한 층을 넘지 못한다. 추론 자체를 없앨지는 다시 정한다 |
| 단계별 모델 설정 | `session_runner.rs:1651`의 호출자가 시험 모듈뿐 | 숨김 — 설정 화면을 가린다. 지금: `af`가 능력을 줄 때만 보임 (`af.stage_models`) |
| 리뷰 패널 | `features/af_cli/review.rs:25-26`이 `afdesk/6`·`afdesk/8`을 요구, 실제 `af`는 §6.3 참조 | 숨김 — 코어가 능력을 줄 때까지. 지금: 그대로 숨김 (`af.parallel_review`) |
| 노력 수준 `max` | 코어 `crates/af-cli/src/start.rs:2191`이 거부 | 숨김 (선택지). 지금: `af`가 능력을 줄 때만 보임 (`af.effort_max`) |
| `agy` 비용을 다른 프로바이더 단가로 계산 | `af-desk-db/src/read.rs:4041-4060` | 연결 — 단가를 모르면 빈 값으로 표시 |
| `prFeedback` 설정 | `af-desk-db-base/src/settings.rs:1377-1391`, `af-desk-server/src/session_pr_feedback.rs` 연결 | 연결 (#2363) — `sessions.pr_feedback` 활성화, 직접 시작한 세션 PR의 체크 실패·신뢰된 수정 요청·충돌을 확인 항목과 `session.pr_feedback` 이벤트로 전달 |
| 보조 모델 설정(`utilityModel`) | `af-desk-server/src/utility_model.rs` 연결 | 연결 (#2363) — `settings.utility_model` 활성화, 제목·알림 요약은 `display_text`, 후속 제안·인수인계 요약은 `text_only_one_shot` 능력 검증 후 비동기 보조 작업에 사용 |
| 외부 MCP가 자동·전체 권한에서 승인 없이 붙음 | `providers/mod.rs:1194-1206`, `providers/claude.rs:1270-1278` | 연결 (P6) |
| 설정 파일 쓰기 API의 `.git` | X05 | 연결 (P8) |
| Mac 앱 설정 화면의 로그인 터미널이 원격 여부를 확인하지 않음 | `desk-gpui/src/main.rs:10313-10325`, 계정 화면은 `:17482-17491`에서 확인 | 연결 — 계정 화면의 판정을 같이 쓴다 |
| PM 계획 승인 | `af-desk-db/src/pm_swarm.rs:903`, `:926`의 호출자 0건 | 보류 — 호출자가 없다. ADR-0034를 채택하면 그때 연결한다 |
| 세션의 도구 승인 질문 | 서버 경로는 `routes_batch3/mod.rs:1006-1007`에 있고 웹·Mac 앱·모바일에 호출 코드 0건 | 연결 — "물어보고 실행"이 성립하려면 답할 화면이 있어야 한다. 지금: 웹 받은함에 연결됨 |
| 루틴의 "깨어나면 한 번 실행" | `schedule.rs:2377`의 검증 목록에만 존재 | 숨김 (선택지). 지금: 연결됨 (`bots.routine_run_once_on_wake`) |
| 스킬 잠금 파일의 서명 주장 | `skills/skills.lock.json`에 서명 필드 0건 | 내장 스킬 잠금 파일은 SHA-256 해시로 파일 무결성을 확인한다. |
| 블랙박스 노드를 일반 모델과 같은 전체 우회로 취급 | 기존 `origin/main` `server-rs/crates/af-desk-server/src/session_runner.rs:6363` 등에서 `is_blackbox: false`로 고정(기본 설정에서는 `providers.blackboxModels`가 비어 있어 블랙박스 대상이 없으나 `startMeta.blackbox`·`role == "blackbox"`·`providers.blackboxModels` 지정 시에도 전체 우회 인자가 전달될 수 있었음; R08) | 연결 (P9) — 정규화·기본 모델 해석 후 `effective_autonomy`에서 작업 폴더 자동 편집 이하로 제한 |

### 5.2 감사 보고에만 있고 다시 확인하지 못한 항목 `[미확인]`

판정은 잠정이다. 각 줄을 처리하는 PR에서 먼저 `파일:라인`으로 확인하고, 사실이 아니면 줄을 지운다. 이번에 다시 확인하다가 감사 보고 두 줄이 틀린 것을 찾았다: "이벤트 트리거를 쏘는 내부 코드가 없다"(`automation_engine.rs:1625`에 존재)와 "한도 자동 재시도가 정지를 다시 확인하지 않음"(`origin/main` 기준 `server-rs/crates/af-desk-server/src/session_runner.rs:6416` `run_gated_session_turn_attempt`, `:6491` `spawn_session_turn` `enforce_stop_policy`, `:7350` `session_not_found` 재시드 `enforce_stop_policy`, `:8465` `maybe_schedule_usage_limit_auto_retry` 내 `enforce_provider_policy`, `:8842`/`:9162` 페일오버 사전 점검에서 모두 정지를 재확인함).

| 항목 | 잠정 판정 |
|---|---|
| "이 프로젝트" 자동화가 첫 프로젝트에서 실행됨 | 연결 |
| 명령 팔레트의 "전체 봇 멈춤"이 화면 이동만 함 | 연결 — `stop_decision`의 입력을 바꾸는 한 경로로. 지금: 웹은 팔레트에서 바로 멈춘다 |
| 모델 선택이 관리 모드를 말없이 켬 | 연결 — 화면에 표시. 확인함: 웹(`af-start-dialog.tsx:508-511`)과 Mac(`af_start_modal.rs:548-580`)은 모델을 고를 때만 `managed`를 켜고, 이를 알리는 화면 문구는 없다. #708 2·3단계에서 모델 연결과 함께 닫는다(§5.3) |
| 홈 화면 문구, 방 배너의 시간·횟수 문구, "읽기 전용 기본값", 예산 알림 문구, "자동 설치" 문구 | 확인함(#689). 홈은 프로젝트 조회, 생각 스튜디오는 임시 작업 공간, 업데이트 설정은 버전 확인을 안내한다. 방은 서버가 보낸 파이프라인 전달 한도를 표시한다. 공장 항목이 예산 한도에 도달하면(`ItemBudgetExceeded`) 그 항목을 보류하고 받은함에 `needs_you` 알림을 `high` 우선순위로 올린다. 일일 예산에 따른 루프 일시 중지(`PauseReason::DailyBudget`)와 사용량 보고서의 예산(`/api/usage/budgets`)은 받은함 항목을 만들지 않는다. |
| 방 참여자 상한이 조용히 6으로 잘림 | 연결 — 초과는 거부하고 이유를 보여 준다 |
| `providers.autoSwitchOnLimit` 최상위 키 | 보류 |
| 워크플로 실행 등급, 웹훅으로 봇 깨우기 | 숨김. 지금: 웹훅은 연결됨 (`channels.webhook_bot_wake`) |
| `af start`가 거부하는 모델 선택지 | claude: 연결 — 서버 조회 목록을 그대로 보이고, 서버가 `--model worker=claude:<이름>`과 `--managed`로 넘긴다. codex: 숨김 유지 — 사유는 "codex 관리 모드 비용 미관측" 하나다(2026-12-10 소유자 결정 E, [#708](https://github.com/chonamdoo/agentflow-desk/issues/708), §5.3) |
| 웹 QA 탭의 노드 상태 고정값, 웹 장애 화면의 계약 불일치 | QA 감사 결과와 함께 판정(§9). 지금: 웹은 노드 상태를 서버에서 읽는다 |
| 모바일: QA 승인자 기록, MCP 토글 403, iOS "범위를 좁혀 승인", Android 푸시 표시 | 차례로 연결, 숨김, 숨김, 표시 수정 |
| Mac 앱: 능력 배너가 실패 시 열림 | 연결 — 모르면 닫는다(ADR-0027) |
| 스킬: 지침 포인터에 "불러옴" 기록, 자동 주입을 끄는 화면 없음 | 기록 이름 수정, 판정 보류 |

### 5.3 `af start` 모델 선택 개정 (2026-12-10, 소유자 결정 E·D, [#708](https://github.com/chonamdoo/agentflow-desk/issues/708))

§5.2의 "`af start`가 거부하는 모델 선택지" 줄을 숨김에서 "claude 연결, codex 숨김 유지"로 바꿨다. 소유자 결정 3("숨김만")은 이 한 줄에서만 바뀐다. 계약은 `CONTRACTS.md` §7.7("시작 보류 사유"), §28(`af.unverified_start_models`), §30.7("`af start` 모델 선택")에 있다.

- **E: claude 연결.** 모델 목록의 원본은 서버의 실행 중 조회 하나다(`model_discovery.rs:320` `warmup`, `:325` `refresh_stale_providers`). 서버는 고른 모델을 `--model worker=claude:<이름>`으로 바꾸고 `--managed`를 붙인다. 코어 고정 판은 `--managed`와 함께 온 `claude:<이름>`을 형식만 보고 받는다(#708 본문 3번에 적힌 코어 `start.rs:2131-2145`, 이 PR에서 코어를 다시 열지 않음). 웹과 Mac의 손 목록(`AF_START_ACCEPTED_MODELS`, `FALLBACK_MODELS_BY_PROVIDER`, `desk-protocol` 사본)은 2·3단계에서 지운다.
- **codex 숨김 유지.** 관리 모드 워커의 비용은 claude일 때만 CLI 보고값(`total_cost_usd`)으로 남고, codex 관리 모드 워커는 항상 `usd: null`이다(#708 정정 댓글의 코어 `managed.rs:1568-1572`). codex 관리 모드를 열면 일일 예산이 있는 프로젝트에서 공장이 새 실행을 멈춘다. 그래서 codex는 모델 하나하나가 아니라 프로바이더 단위로 숨기고, 숨김 사유를 이 하나로 적는다. 서버도 codex 모델을 지정하거나 관리 모드(`managed == true`)를 켠 시작 요청을 거부한다. 이때 `provider`는 정식 id로 정규화해 비교한다(`CONTRACTS.md` §30.7).
- **D: 보류 사유 표시.** 공장 루프는 오늘 비용이 `Unknown`이거나 비용을 읽지 못하면 새 실행을 시작하지 않는다(`loop_task.rs:1836-1848` `cost_unverified_throttle`, `:1943` `start_throttled`). 결정 당시 이 이유는 `lastError` 문자열(`cost_unknown: <사유>`, `:1839`)에만 남았고 공장 화면은 이 값을 읽지 않았다. 지금은 웹의 시작 보류 안내가 이 이유를 보인다. 비용 미관측은 host 세션 워커에서도 생기므로(#708 댓글의 코어 `interp.rs:188`) D는 E와 무관하게 필요하다.
- **철회한 선택지.** 코어 `pricing.json`에 가격을 더하는 안은 관리 모드 비용 경로가 가격표를 읽지 않아 효과가 없다. codex 관리 모드가 필요해지면 코어 §16.2 변경(codex 관리 모드 usage 관측과 가격표 `source` 형식)을 별도 코어 이슈로 연다.
- **관리 모드 표시.** §5.2의 "모델 선택이 관리 모드를 말없이 켬" 줄은 E를 화면에 내는 2·3단계에서 함께 닫는다. 모델을 고르면 워커를 띄우는 주체가 host 세션에서 제어기로 바뀌므로 화면이 이를 알린다.
- **모델 검사.** 모델은 바꾸지 않는다.
  - `policy_model`(P1–P10)은 정지, 프로바이더 끄기, 허용 목록, 권한을 판정한다. E의 형식 변환은 판정 뒤의 `af` 인자 매핑이다. codex 거부는 `af start` 입력 범위의 검사이고, 코어가 `--effort max`를 거부하는 것과 같은 층이다. 정책 함수의 입력과 결과는 바뀌지 않는다. #676도 같은 근거로 모델을 바꾸지 않았다.
  - `factory_loop_model`은 항목 상태 기계와 일일 예산 정지를 다룬다. D는 이미 있는 시작 보류를 읽기 전용 필드로 보일 뿐이고, 전이와 시작 판정을 바꾸지 않는다. 비용 미확인 보류 자체는 지금 모델에 없다. 보류 동작을 바꾸는 변경이 오면 그때 모델에 넣는다.
- **단계.** 0 설계(이 절) → 1 서버 → 2 웹 → 3 Mac이고, 단계마다 PR 하나다. 수락 명령은 #708 결정 댓글의 표를 따른다.
- `[미확인]` claude CLI가 `claude-fable-5-2`의 `total_cost_usd`를 보고하는지. 유료 호출이라 실측하지 않는다. 보고값이 없으면 비용은 `null`로 남고 D가 사유를 보인다.
- `[미확인]` claude 조회 목록에 별칭(`opus` 등)이 `resolvedId` 없이 섞여 오는지. 1단계에서 가짜 프로바이더로 정하고, 섞여 오면 `CONTRACTS.md` §30.7의 변환 규칙을 다시 본다.

## 6. 검증 구조

### 6.1 약속 원장 — Class A

`docs/qa/desk-feature-map.md`에 `effect` 칸을 둔다. 칸에는 그 줄의 약속을 실제 서버로 확인하는 여정 id를 적는다. `af-feature-map-check`가 다음을 검사한다: 사용 가능으로 표시된 줄은 효과 여정이 하나 이상 있고, 그 여정 파일이 있고, 마지막 도구 실행 결과가 통과다. 셋 중 하나라도 아니면 그 줄은 빨간 목록에 있거나 능력 깃발로 숨겨져 있어야 한다(ADR-0027).

PR의 완료는 "건드린 원장 줄의 효과 여정이 통과"다. 원장에 줄이 없는 사용자 기능은 병합할 수 없다.

삭제 조건: 없다. 숨긴 기능의 줄은 `hidden`으로 남긴다.

### 6.2 효과 여정과 빨간 목록 — Class A

- 효과 여정은 저장된 값이 아니라 결과를 단언한다. 소비자 코드를 지우면 실패해야 한다.
- 안전 약속은 거부 경로를 반드시 단언한다(정지 중, 꺼짐, 거절, 권한 밖).
- 빨간 목록(`tests/journeys-redlist/`)은 "실패해야 통과"로 실행한다. 여정이 통과하기 시작하면 실행이 실패하고, 그 파일을 `tests/journeys/regression/`으로 옮기라고 알린다. 결함을 새로 찾으면 고치기 전에 여기에 먼저 넣는다. 지금은 비어 있어서 폴더가 없다.
- 러너 보강: 전체 우회 인자 기록, "호출 없음" 단언, 모바일 권한 범위 행위자.

삭제 조건: 없다.

### 6.3 실제 고정 `af` 바이너리와의 능력 계약 시험 — Class A

고정된 `af` 바이너리를 임시 저장소에서 실행해 능력 목록을 읽고, Desk 소스가 요구하는 능력 상수와 비교한다. 유료 호출은 없다.

기준선 — 코어 `agentflow-core@5942482`에서 직접 빌드한 `af`(`af 2.0.0-alpha.2`, sha256 `fd6d065a21c1…`)를 빈 저장소에서 `af install`한 뒤 `.git/agent-flow/kit/kit.json`의 `kit.capabilities`를 읽었다:

```
["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"]
```

그날 Desk 소스가 요구하던 능력은 `afdesk/5`(`features/af_cli/compositions.rs:26`, 사용자 정의 작업 흐름), `afdesk/6`·`afdesk/8`(`features/af_cli/review.rs:25-26`, 리뷰)이다. 세 개 모두 그 `af`가 주지 않았다. 지금 병렬 리뷰는 `afdesk/9`를 요구하고, 저장소의 코어 원본은 `afdesk/1`부터 `afdesk/12`까지 준다. Desk의 단위 시험은 가짜 `kit.json`에 `["afdesk/1", "afdesk/5"]`를 적어 놓고 통과한다(`compositions.rs:1981`). 다른 보고서에 나온 고정 바이너리(sha256 `83802321…`)는 이 환경에 없어서 확인하지 못했다 `[미확인]`.

현재 계약 시험은 macOS arm64용 `af 2.0.0-alpha.2`(SHA-256 `acb0c4f586e9a615ca030090017f3e39fdb041fa8f36c77109f6195984642a7f`)를 사용한다. 이 빌드는 `afdesk/1`부터 `afdesk/5`까지 제공한다. 고정 바이너리를 설치한 호스트에서 `bash tools/check-adr-ci.sh --stage pinned-af`를 실행한다. 시험은 `AGENT_FLOW_STATE_ROOT` 또는 기본 상태 디렉터리의 `tools.lock.json`을 읽는다. 파일이 없거나 버전 또는 SHA-256이 다르면 실패한다.

이 빌드의 최상위 도움말은 일부 동사를 생략한다. 시험은 `reconcile`과 `status --board`의 실제 응답을 확인한다. Desk가 생성하는 `pm-start`, `unhold`, `approve`, `decide`, `act` 호출은 이 빌드에서 종료 코드 2와 `unknown or unsupported command`를 반환한다.

GitHub의 `ubuntu-latest`는 고정 바이너리를 설치하지 않는다. 기본 Stage 8은 외부 저장소 자격 증명 없이 실행하는 시험만 맡는다. 고정 바이너리의 검증 결과는 전용 명령에서 확인한다.

삭제 조건: 없다. 코어와의 계약이다.

### 6.4 변이 시험 — Class B

안전 가드를 한 곳씩 무력화한 서버를 빌드하고 여정 전체를 돌려, 기준선에서 통과하던 여정이 하나라도 실패하면 "검출", 아니면 "생존"으로 센다. 기준선 측정:

| 무력화한 가드 | 위치 | 새로 실패한 여정 | 결과 |
|---|---|---|---|
| 봇 워크플로의 전체 정지 확인 3곳 삭제 | `af-desk-db/src/bot_workflows.rs`의 `check_estop(tx)?` | 0 | 생존 |
| 역할 턴의 전체 정지 확인 삭제 | `session_runner.rs:6215` | 0 | 생존 |
| 모바일 권한 범위 거부 목록 전체 무력화 | `auth.rs:1012` `is_cds_denied_path` | 0 | 생존 |
| 설정 파일 쓰기의 금지 디렉터리 목록 비움 | `features/read_api/system_fs.rs:53` | 0 | 생존 |
| 프로바이더 끄기 판정을 항상 "켜짐"으로 | `af-desk-db-base/src/settings.rs:1924` `is_provider_disabled` | 0 | 생존 |
| 그룹 방 시작 시 전체 정지 확인 삭제 | `room_runner.rs:3113` | 0 | 생존 |
| 전체 정지 해제를 누구나 가능하게 | `routes_batch3/mobile_parity.rs`의 소유자 확인 2곳 | 0 | 생존 |
| 무인 거부 권한을 전체 우회 인자로 바꿈 | `providers/claude.rs:926-928` | 0 | 생존 |

8개 중 8개 생존(100%). 변이마다 서버를 다시 빌드했고(`Compiling af-desk-server` 확인), 여정 결과는 여덟 번 모두 기준선과 같은 통과 20, 실패 1이었다. 측정 뒤 원본으로 되돌려 다시 빌드했고 `git status -- server-rs`는 비어 있다. 그날의 여정 묶음은 안전 가드가 사라져도 알아채지 못했다.

삭제 조건: 정책 모듈의 거부 분기가 모델에서 생성한 시험으로 전부 덮이고, 세 달 연속 생존 0건이면 수동 변이 목록을 지운다.

### 6.5 도구가 만드는 완료 보고 — Class B

에이전트가 쓰는 완료 글을 도구 출력으로 바꾼다. 도구 하나가 커밋과 트리 해시, 실행한 명령, 종료 코드, 로그의 SHA-256, 빨간 목록 개수, CI 미실행 줄 수, 모델 출력 해시를 JSON으로 쓴다. PR 본문에는 이 파일만 붙인다. 사람이나 에이전트가 손으로 쓴 "통과"는 증거로 치지 않는다. 같은 커밋에서 누구나 다시 만들어 비교할 수 있다.

삭제 조건: 호스팅 CI가 다시 돌고 `main` 보호가 같은 항목을 필수 검사로 요구하면 지운다.

### 6.6 죽은 쓰기 린트와 주간 소유자 점검표 — Class B

- 죽은 쓰기 린트(`af-adr-lint`): 쓰는 곳은 있는데 시험 밖에서 읽는 곳이 없는 설정 키와 DB 열, 호출자가 시험뿐인 공개 함수를 센다. `prFeedback`, 단계별 모델, PM 계획 승인이 이 유형이다. 처음에는 개수만 출력하고, 그다음 줄어들기만 하는 목록으로 바꾼다. 삭제 조건: 설정 키가 단일 스키마에서 생성되어 읽는 쪽 없는 키가 컴파일 오류가 되면 지운다.
- 주간 소유자 점검표: 도구가 원장에서 초록 줄 10개를 뽑아 목록으로 준다. 소유자가 설치된 앱에서 직접 해 보고 됨·안 됨을 적는다. 안 됨은 그날 빨간 목록 여정이 된다. 실사용 기록이 없는 지금, 이것이 세 번째 고리(실제 사용)의 유일한 측정이다. 삭제 조건: 앱이 실패 이벤트를 스스로 기록하고 그 기록이 원장 줄과 연결되면 지운다.

## 7. 순서와 되돌리기

이슈 1개 = PR 1개다. 앞 PR이 병합되기 전에 다음으로 가지 않는다.

| # | 내용 | 관찰 모드 | 되돌리기 |
|---|---|---|---|
| 1 | 빨간 목록 실행 방식, 러너 보강(위험 인자 기록, 호출 없음 단언, 모바일 행위자) | 시험 코드만 바뀜 | PR 되돌림 |
| 2 | 완료 보고 생성 도구. `tools/check-adr-ci.sh`에 여정과 빨간 목록 실행 단계 추가(호스팅 CI가 멈춰 있는 동안에는 구현자가 로컬에서 돌리고 보고 파일을 PR에 붙인다 — 소유자 결정 2) | 한 주는 보고만, 그 뒤 보고 없는 PR은 병합하지 않음 | 단계 제거 |
| 3 | 원장에 다섯 기능의 줄 추가. `CONTRACTS.md` 개정은 끝났다(§4.4) | 문서만 | PR 되돌림 |
| 4 | 정책 모듈(순수 함수 네 개) 추가, 모든 실행 지점에서 계산만 하고 실제 동작과 다르면 이벤트로 기록 | 그림자 모드 — 동작 변화 없음 | 모듈 제거 |
| 5 | 정지 집행(P1). 실행 지점이 정책을 거치지 않으면 실패하는 구조 린트 추가 → X02 통과 | 4번의 불일치 기록으로 영향 범위를 먼저 봄 | PR 되돌림, 데이터 변경 없음 |
| 6 | 프로바이더 끄기와 모델 해석 집행(P3·P4·P5). 대체하던 호출 자리를 정책 함수의 거부로 바꾼다. 허용 목록 초깃값은 지금 켜져 있는 조합 → X03·X04 통과 | 위와 같음 | PR 되돌림 |
| 7 | 권한 축소와 승격 출처(P2·P6) | 위와 같음 | PR 되돌림. 저장된 값은 건드리지 않고 읽을 때 판정 |
| 8 | 거절과 보호 경로(P7·P8) → X01·X05 통과 | — | PR 되돌림 |
| 8-QA | QA: 임대와 증거가 없는 결과 보고 거부, 승인자를 세션에서 기록(§9.1) → X06 통과 | 한 주는 거부 대신 이벤트만 기록 | PR 되돌림 |
| 9~11 | §5의 숨김을 웹, Mac 앱, 모바일로 나눠서. 코드와 저장 값은 지우지 않는다 | 능력 표지로 가리고 원장에 `hidden` 줄을 남김 | 표지를 되돌림 |
| 12 | 원장 `effect` 칸 검사 | 경고 → 차단 | 검사 끔 |
| 13 | 죽은 쓰기 린트 | 개수만 → 줄어들기만 하는 목록 | 린트 끔 |
| 14 | `af` 능력 계약 시험 | — | 시험 제거 |
| 15 | 변이 시험 스크립트 | 야간 실행, 임계값은 §3 | 스크립트 제거 |
| 16 | 정책 산문 문서 정리 — 보류. 소유자가 승인하지 않았다(결정 3). 문서를 지우지 않는다 | — | — |
| 17 이후 | 숨긴 기능을 다시 넣기. 기능 하나가 PR 하나다. 그 기능의 효과 여정을 먼저 쓰고(처음에는 빨간 목록), 통과하면 표지를 켠다 | 표지가 꺼진 채로 병합 | 표지를 끔 |

1~3번은 제품 동작을 바꾸지 않는다. 4번의 그림자 기록이 실사용 기록이 없는 상황에서 5~7번의 영향을 미리 보는 유일한 자료다.

### 7.1 구현자용 수락 명령

구현을 맡은 에이전트는 PR마다 아래 명령의 출력과 종료 코드를 PR 본문에 그대로 붙인다. 손으로 쓴 "통과"는 증거가 아니다. 공통 명령은 모든 PR에 붙인다.

공통:

```sh
sh tools/lint-diff.sh --staged
cargo run --release --manifest-path design/model/Cargo.toml --bin policy_model; echo "rc=$?"
cargo run --release --manifest-path design/model/Cargo.toml --bin check_model_drift -- --repo-root . --strict; echo "rc=$?"
cargo build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server -p af-journey-runner
for f in $(find tests/journeys -name '*.journey.json' ! -name 'TEMPLATE.journey.json' | sort); do server-rs/target/debug/af-journey-runner run --tier fake --only "$f" >/dev/null 2>&1; echo "$? $f"; done
```

| PR | 추가로 붙일 것 | 통과 조건 |
|---|---|---|
| 1 | 빨간 목록 6개를 새 실행 방식으로 돌린 출력 | 6개 모두 "실패해야 통과"로 종료 코드 0. 가짜 CLI 기록에 전체 우회 인자가 남는 단위 시험 |
| 2 | 완료 보고 JSON, 같은 커밋에서 두 번 만든 파일의 비교 | 두 파일의 명령·종료 코드·해시가 같다 |
| 3 | 원장에 추가한 줄 | 코드 변경 0줄 |
| 4 | 그림자 불일치 이벤트를 세는 여정 출력 | 기존 여정의 통과·실패가 PR 전과 같다(동작 변화 없음) |
| 5 | `x02`의 러너 출력 | `x02` 종료 코드 0, 파일을 `tests/journeys/regression/`으로 옮김. 정책을 거치지 않는 실행 지점을 넣은 고정 예제에서 구조 린트가 실패 |
| 6 | `x03`, `x04`의 러너 출력 | 둘 다 종료 코드 0. 실행 경로에서 `auto_fallback_ids` 호출 0건 |
| 7 | 요청 본문·모바일 표준 권한으로 승격을 시도하는 새 여정 | 세션 권한이 "물어보고 실행" 이하 |
| 8 | `x01`, `x05`의 러너 출력 | 둘 다 종료 코드 0 |
| 8-QA | `x06`의 러너 출력, 고친 `mobile_qa_contract` 시험 | `x06` 종료 코드 0. 임대 없는 보고가 `PASS`가 되는 단언이 시험에서 사라짐 |
| 9~11 | 숨긴 항목마다 능력 표지 이름과 원장 줄 | 숨긴 화면의 선택자가 기능 지도에 `hidden`으로 표시됨. 삭제한 코드 0줄, 삭제한 DB 열·설정 키 0개 |
| 12~15 | 각 도구의 출력 | §3의 값 |

멈추고 묻는 조건(`IMPLEMENTER-GUIDE §5`):

- 빨간 목록 여정을 통과시키려면 여정 파일의 약속을 바꿔야 할 때. 여정이 아니라 코드를 고친다.
- 정책 모듈 밖에 실행 종류별 예외를 넣어야 할 때. 모델을 먼저 고치고 반례 0건을 다시 보인다.
- 기존에 통과하던 여정이 실패로 바뀔 때. `feature/j07-decision-cards`는 기준선에서 이미 실패이므로 제외한다.
- §5.2의 줄이 확인해 보니 사실이 아닐 때. 줄을 지우고 근거를 남긴다.
- `CONTRACTS.md`와 어긋날 때.

금지: 시험 건너뛰기·끄기, 빨간 목록 파일 삭제, 유료 모델 호출 시험, 원장 직접 수정, 3번 PR 전에 5~8번 착수, 숨긴 기능의 코드·저장 값·문서 삭제.

## 8. 소유자 결정 (2026-12-09, [#649](https://github.com/chonamdoo/agentflow-desk/issues/649))

| # | 물음 | 결정 | 반영한 곳 |
|---|---|---|---|
| 1 | 전체 정지의 범위를 넓히는 계약 변경 | 예. 전체 정지는 Desk 서버가 시작하는 모든 실행을 멈춘다. 소유자가 직접 시작한 실행도 정지 중에는 거부된다 *(2027-01-02 결정 5로 대체, §11)* | `CONTRACTS.md` §26.3, §30.3. 모델 `P1`(§4.3) |
| 2 | 독립 검증의 자리 | 도구가 만든 완료 보고(§6.5)로 대신한다. 호스팅 CI 결제 복구와 `main` 보호는 나중이다 | §7의 2번 PR. 그 PR이 병합되기 전까지 "통과"를 독립으로 확인하는 장치는 없다 |
| 3 | 기능 삭제 목록과 문서 삭제 | 숨기기까지만 한다. 코드·저장 값·문서는 지우지 않는다. 숨긴 기능은 나중에 다시 넣는다 | §5의 판정(숨김·보류), §7의 9~11번·16번·17번 이후 |
| 4 | `af start` 모델 선택과 공장 비용 미확인 보류 (2026-12-10, [#708](https://github.com/chonamdoo/agentflow-desk/issues/708)) | E + D. claude는 서버 조회 목록을 연결하고, codex는 관리 모드 비용 미관측을 사유로 숨김을 유지한다. 공장 화면은 비용 미확인으로 새 실행을 멈춘 이유를 보인다. 결정 3은 §5.2의 한 줄에서만 바뀐다 | §5.2, §5.3, `CONTRACTS.md` §7.7, §28, §30.7 |
| 5 | 전체 봇 멈춤(E-Stop) 전면 폐기 (2027-01-02, [#5237](https://github.com/chonamdoo/agentflow-desk/issues/5237)) | 전역 E-Stop(`desk_flags.estop`, `POST /api/bots/estop`, `/release-challenge`)을 모바일·웹·Mac·서버·API·DB·형식 모델·계약까지 전면 폐기한다. `estop_epoch` 세대 카운터와 독립 안전장치는 유지한다 | §11, `CONTRACTS.md` §7.7·§11·§26.3·§26.4·§30.2·§30.3, `design/model/src/bin/abort_model/estop_retirement.rs`, `design/model/src/bin/policy_model/estop_retirement.rs` |

## 9. QA 기능과 정책

소유자 요청으로 QA 화면과 정책도 같은 방법(화면 → API → 저장 → 실행 → 효과)으로 확인했다. 정본은 `CONTRACTS.md` §27이다.

### 9.1 정책과 코드가 어긋나던 곳 (이 세션에서 확인)

| 정본의 규칙 | 2026-12-09의 코드 | 판정 |
|---|---|---|
| `:1526` PASS는 필수 시험이 모두 통과하고 결속 사슬이 맞을 때만 | 승인하지 않았고 노드가 가져간 적도 없는 요청에 `{"verdict":"pass"}`만 보내도 `PASS`로 기록된다. 저장소의 시험이 이 동작을 단언한다(`af-desk-server/tests/mobile_qa_contract.rs:262-285`). 실패 여정 `x06-qa-pass-requires-lease-and-evidence`: `status 200 != 409`, 응답은 `"verdict":"PASS"`, `"leaseId":null`, `"bindingChain":null`, `"tests":[]`이고 `builtCommitSha`에는 요청한 커밋이 그대로 채워져 있다 | 연결 — 임대와 증거가 없는 보고는 거부. 지금: 지켜진다 (`r10-qa-lease-evidence-and-session-approver-effects`) |
| `:1508` 승인은 사람만, 두 번 승인은 한 번과 같다 | 승인자는 요청 본문의 문자열이고 없으면 `"local-human"`이다(`routes_batch2/automations_github_qa.rs:2443-2447`). 로그인한 세션에서 가져오지 않는다 | 연결 — 승인자는 세션에서 (P6과 같은 원칙). 지금: 위와 같은 여정이 지킨다 |
| `:1517` QA 전용 체크아웃에서 `HEAD == commit_sha`일 때만 빌드 | 노드가 외부 실행기에 넘기는 인자에 커밋이 없다(`af-qa-node/src/executor.rs:232-250`) | 숨김 — 결속이 집행될 때까지 "원격 PR 검증" 카드를 능력 깃발로 숨긴다. 지금: 노드가 커밋을 실행기에 넘긴다 |
| `:1502` 커밋 SHA는 서버가 가진 `af` 투영에서만 | 서버는 본문의 `commitSha`를 필수로 받는다(`af-desk-db/src/write.rs:3030-3037`). 웹의 요청 본문 형식에는 그 필드가 없다(`app/packages/contracts/src/qa.ts:117-123`). 웹에서 만든 QA 요청은 400이 된다(코드를 읽어 확인, 실행은 안 함) | 연결 — 서버가 투영에서 채운다. 지금: 지켜진다 (`x06b-qa-projection-commit-sha-enforcement`) |
| `:1501` QA 결과는 완료·병합을 승인하지 않는다 | 계약 형식에서 `isAfRunDone`이 항상 거짓이다(`app/packages/contracts/src/qa.ts:114`). 위 시험 `:285`도 이를 단언한다 | 지켜지고 있다 |

QA 서버 시험 파일 12개는 그날 전부 CI 미실행 목록에 있었다. QA를 다루는 여정은 `usecase/u03-pm-briefing`의 요청 생성과 승인 두 단계뿐이었고, 가져가기·보고·판정을 다루는 여정은 없었다.

### 9.2 화면의 약속 (감사 보고, 다시 확인하지 못함 `[미확인]`)

| 화면 문구 | 보고된 실제 동작 | 잠정 판정 |
|---|---|---|
| "로컬 바로 점검 — PR 없이 즉시 실행" 버튼 | 오른쪽 브라우저 패널을 열 뿐이고 실행을 시작하지 않는다. 로컬 점검 결과는 저장되지 않는다 | 숨김 — "즉시 실행" 문구를 "점검 패널 열기"로 |
| "@app-qa-verifier에게 맡기기" | 봇 추가 화면의 견본일 뿐 서버에는 그 봇이 없다. 사용자가 만들지 않았으면 호출이 닿지 않는다 | 숨김 — 봇이 있을 때만 안내를 보인다 |
| "iOS는 터치 자동 입력을 지원하지 않습니다" | 코드에는 외부 도구가 있을 때 iOS 탭·입력이 구현되어 있다 | 문구를 코드에 맞춘다 |
| "원격 노드 대기" 상태 | Mac 앱은 조회가 실패해도 "연결됨"으로 시작한 값을 유지하고, 웹은 `nodeOnline = true`가 기본값이며 노드 조회를 하지 않는다(웹 쪽은 `components/qa/task-qa-tab.tsx:231`에서 확인) | 연결 — 모르면 "알 수 없음"으로 표시 |
| "실기기 확인 필요(자동 판정 없음)" 목록 | 각 클라이언트의 고정 목록이다 | 유지 — 약속이 아니라 안내다 |
| 모바일의 QA 승인 | 승인자가 `"local-human"`으로 기록된다 | 9.1의 둘째 줄과 같이 처리 |

### 9.3 이 설계와의 관계

2026-12-09의 제품에는 시나리오(사전 조건·행동·기대 결과), 플랫폼별 실행 이력, 불안정 표시, 단계별 화면 증거, 회귀 비교를 저장하는 모델이 없었다(QA 표는 요청·시도·증거·임대·노드뿐이었다 `[미확인]`). 이 ADR은 그런 현황판을 설계하지 않는다. 다만 §6의 약속 원장이 그 자료가 된다. 원장의 줄이 시나리오이고, 효과 여정의 단계가 행동과 기대 결과이며, 도구가 만든 완료 보고가 실행 이력이다. 제품용 QA 현황판을 만들지는 원장이 채워진 뒤에 따로 정한다.

QA 정책에서 이 ADR이 그대로 쓰는 원칙은 둘이다. QA 결과는 참고 증거이고 완료 판정은 `run.done`뿐이다(이미 지켜진다). 통과는 보고한 쪽의 말이 아니라 결속된 증거로만 기록한다(그날은 깨져 있었고 지금은 지켜진다. 개발 과정의 자기 신고 문제와 같은 종류다).

## 10. 이 ADR이 하지 않는 것

- 제품 코드 수정, 문서 삭제. 추가한 것은 실패 여정 6개(§1의 5개와 §9의 QA 1개), 정책 모델, 이 문서, 소유자 결정 뒤의 `CONTRACTS.md` 개정(§4.4), 이슈 [#649](https://github.com/chonamdoo/agentflow-desk/issues/649) 하나다.
- 새 제품 기능. ADR-0034의 task·swarm 위임은 이 ADR의 정책 함수가 들어간 뒤에 다시 본다.
- 실기기와 시뮬레이터 시험의 대체. 그 시험은 화면이 그려지는지를 본다. 이 ADR은 화면 뒤의 약속이 지켜지는지를 본다.

---

## 11. 2027-01-02 개정: 전체 봇 멈춤(E-Stop) 전면 폐기 (`#5237`)

2026-12-09 소유자 결정 1(전역 E-Stop 범위 확대)과 §4.1 `P1`의 전역 E-Stop 분기, §4.2 `stop_decision`의 `estop_active` 입력, §4.3 `estop_role_only`·`sweep_bot_only`·`sweep_signals_af`는 **2027-01-02 소유자 결정([#5237](https://github.com/chonamdoo/agentflow-desk/issues/5237))**으로 폐기됐다. 위 §1~§10의 본문은 2026-12-09 시점의 역사 기록으로 보존한다.

### 11.1 폐기 대상과 보존 대상

- **폐기 대상**: 전역 비상 잠금 상태(`desk_flags.estop` 켜짐 판정), `POST /api/bots/estop`, `POST /api/bots/estop/release-challenge`, MCP `desk_bots_estop`, `af-policy`의 `estop_active` 분기(`StopReason::Estop` 등).
- **보존 대상 (독립 안전장치 및 세대 펜스)**:
  - `host_boot_hold`, `scope_paused`, `project_paused`, `settings.automations.enabled`, 개별 봇/대화/작업/루틴/그룹방 일시정지·중단, 공장 `kill-switch`, `workspace_lease` 폴더 잠금, 승인 보호, 보관 보호.
  - `estop_epoch` **숫자(단조 증가 세대 카운터)**: 원격 작업 계획 서명 바이트(`server-rs/crates/af-protocol/src/hybrid_worker.rs:945`, `:1342`), 복원 차단막, 승인·정책 세대 무효화에 쓰이므로 `0`으로 초기화하거나 삭제하지 않는다. Rust 내부 접근 함수만 중립 이름(예: `execution_generation`)으로 분리하고 DB 열·와이어 서명 필드는 유지한다.

### 11.2 1회성 안전 이행 7대 불변식 (`M1`–`M6`, `R1`)

1. **부팅 이행 순서**: 끊긴 턴 재시작 예약(`server-rs/crates/af-desk-db/src/migrate.rs:874`)보다 `finish_connection` 안에서 1회성 `desk_flags.estop` 이행을 **먼저** 실행한다.
2. **복원 재기록 중지 및 스테이징·교체 경계**: 백업 복원(`server-rs/crates/af-desk-server/src/host_adopt.rs:1185-1196`)이 마이그레이션 뒤 `estop='1'`을 다시 쓰지 않도록 바꾸고, 복원 시 세대 증가(승인 무효화)만 유지한다. 스테이징 단계(`sanitize_and_verify_restored_desk_db`)는 스테이징 `agentflow.db`의 SQLite 정화(`automations.enabled = 0`, `automation_schedules.enabled_override = true` 해제·`false` 보존, `estopped`/`active` 봇 `paused`, `ESTOPPED` 방 `HALTED_LOOP`, 세대 `MAX+1`)만 수행하며 라이브 `settings.json`을 건드리지 않으므로 스테이징 실패 시 운영 경로 무변경이 보장된다. 교체 커밋 단계에서 병합 `estop`(`live || backup`)이 활성이면 ① 라이브 `settings.json`에 `automations.enabled = false`를 먼저 원자 저장·확정(`server-rs/crates/af-desk-db-base/src/write.rs:108`, `write_atomic_json_file`)한 뒤 ② 스테이징 DB를 `rename()`한다(두 단계 사이 크래시 시 라이브 DB는 무변경이다. `live=1`이면 다음 부팅에서 이행을 재실행하고, `live=0`이면 복원을 다시 실행하며 자동화 꺼짐만 남는 fail-safe다).
3. **세대 카운터 보존**: 활성 레거시 DB 이행·복원 시 `estop_epoch`를 단조 증가(+1)시키며 `0`으로 초기화하지 않는다.
4. **무단 자동 실행 `0`회**: 이행은 파일-DB **2단계 크래시 안전 순서**로 수행한다. ① `settings.json` 파일에 `automations.enabled = false`를 먼저 원자적으로 저장·확정(`server-rs/crates/af-desk-db-base/src/write.rs:108`, `write_atomic_json_file`)한 뒤, ② SQLite 트랜잭션에서 `desk_flags.estop`을 지운다(두 단계 사이 크래시·실패 시 다음 부팅에서 `desk_flags.estop`이 남아 멱등 재실행한다). 같은 트랜잭션에서 `estopped`와 `active` 봇을 모두 `paused`로 전환하고, `automation_schedules.enabled_override`는 `true` 덮어쓰기만 해제한다(명시적 `false` 덮어쓰기는 보존, `NULL` 일괄 초기화 금지, `server-rs/crates/af-desk-server/src/automation_engine.rs:714-728`). 팩토리 `autonomy_mode`는 `assisted`로 하향하고(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:1268`), 대기 중인 한도 재개·재시작 이어 하기·완료 점검·워크플로 핸드오프는 만료 처리한다(`pm_swarm_slices` 행 삭제 금지). `ESTOPPED` 방은 `HALTED_LOOP`로 옮겨 영구 잠금을 해소한다. 진행 중인 코딩 `af` run에는 `af abort`나 신호를 보내지 않는다(`M6`).
5. **폐기 쓰기 API 계약**: `POST /api/bots/estop`, `POST /api/bots/estop/release-challenge`는 전환 기간 동안 인증 뒤 본문과 무관하게 `410 Gone` (`code: "estop_retired"`)을 반환하며 요청 본문의 `active`/`estopEpoch`를 해제·권한으로 해석하지 않는다(`R1`).
6. **임시 읽기 호환 조건**: `GET /api/bots/status`의 임시 `estop: false` 호환은 1회성 이행이 실제로 성공한 뒤에만 반환한다. 이행 전·실패 시 `false`로 답하지 않고 롤백·기동 실패 처리한다(`M5`).
7. **독립 안전장치 보존**: 위 §11.1의 독립 안전장치와 `stop_decision` 판정 순서(`host_boot_hold` > `scope_paused` > `project_paused`; `settings.automations.enabled = false`는 자동화 종류의 `scope_paused`로 합산)는 그대로 유지한다.

### 11.3 5-PR 전환 및 Unship 조건

| PR | 범위 | 상태 |
|---|---|---|
| PR 1 | 형식 모델(`design/model/`) → `ADR-0035` → `CONTRACTS.md` 개정 | 이 문서 개정(현 단계) |
| PR 2 | 승인 세대 분리, 복원 구멍·`ESTOPPED` 방 잠금 수정, 이행 함수 준비(미활성) | 진행: `server-rs/crates/af-desk-db/src/estop_retirement.rs`의 `retire_legacy_estop_on_boot`·`retire_legacy_estop_in_staged_db`를 준비하고 호출은 PR 3에서 잇는다 |
| PR 3 | 부팅 이행 활성화 + 복원 재기록 중지 + `410 estop_retired` + MCP 제거 + 이행 성공 후 임시 `estop: false` | 예정 |
| PR 4 | `af-policy` `StopReason::Estop`·내부 `is_estop_active` 검사·변이 게이트 정리 | 예정 |
| PR 5 | 임시 `estop: false` 와이어 필드·이벤트·`410` 스텁 라우트 제거 | UI 2차 완료 후 |

- **호환 이행 함수 Unship 조건**: 지원하는 최소 업그레이드 시작 버전이 PR 3 이상이 되면 부팅 1회성 이행 경로를 제거한다. 오래된 백업 복원을 계속 지원하는 동안 복원 정화 경로는 유지한다.
- **형식 모델 검증**:
  - `design/model/src/bin/abort_model/estop_retirement.rs` (`M1`–`M6`, `M_OVR`, `M_STG`, `R1`, 도달 가능성 `11/11`, 변이 검출 `27/27`)
  - `design/model/src/bin/policy_model/estop_retirement.rs` (실행 종류 9종, `P1_POST`, `P_AUTO`, `P_ORDER`, 입력 `144`, 도달 가능성 `5/5`, 변이 검출 `6/6`)
  - 기존 `policy_model.rs` 공개 심볼은 `server-rs/crates/af-protocol/tests/policy_model_correspondence.rs`가 직접 `include!`하므로 PR 4까지 호환 유지한다.
