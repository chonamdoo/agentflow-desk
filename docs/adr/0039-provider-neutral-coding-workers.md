# ADR-0039: 프로바이더 중립 코딩 작업자 — 능력으로 고르고, 못 쓰면 바꾸지 않고 이유를 보인다

- **상태**: 제안 (Proposed). 방향은 2026-12-22 소유자가 정했다. §10에 닫힌 결정 3개와 남은 결정 1개가 있다.
- **날짜**: 2026-12-22 (같은 날 1라운드 리뷰 반영)
- **기준 커밋**: agentflow-desk `b7c8c983c`, agentflow-core `7c8e505b`
- **적용 범위**: `docs/adr/`, `design/SPEC/CONTRACTS.md`(§3.4·§7.7·§14·§18.2·§53), `design/SPEC/IMPLEMENTER-GUIDE.md`, ADR-0028 §2.2와 agy 노트의 대체 표시. 제품 코드 0줄
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md)(C-2), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md)
- **관련 이슈**: `#2564`(이 일을 "별도 작업"으로 나눈 에픽), `#2566`(계약 §52), `#2586`·`#2587`(공용 프로바이더 등록부), `#2070`(agy 실측), `#2562`(공장 설정 저장)

**소유자 결정(2026-12-22):** "agy도 써야 하고, 추가되는 모델도 같이 되어야 한다."

**결정 한 줄:** 코딩 작업자는 공용 등록부의 능력 답과 선택 함수 하나로 고른다. agy는 `af`가 띄우는 관리형 작업자로 연다. 쓸 수 없으면 다른 프로바이더로 바꾸지 않고 이유를 화면에 보인다.

**범위 밖:** 병합된 변경의 감시와 되돌리기(계약 §52)는 `#2564`가 맡는다. 등록부 자체는 `#2587`이 맡는다. 리뷰어로서의 agy는 `afdesk/8`이 다룬다.

용어 둘을 끝까지 쓴다. **붙이기**(attached)는 Desk가 워크트리에 CLI 세션을 붙이는 길이다. **관리형**(managed)은 `af run-tasks`가 작업자를 직접 띄우고 OS 샌드박스(운영체제가 쓰기를 막는 장치)로 가두는 길이다.

이 문서에서 프로바이더 이름은 **지금 코드의 사실, 등록부에 적힐 값, 실측 대상**을 말할 때만 나온다. 규칙은 이름을 쓰지 않는다.

---

## 1. 확인한 사실

코드 읽기로 확인했다. 줄 번호는 기준 커밋의 것이다. 실행으로 재현하지는 않았다.

### 1.1 이름으로 가르는 곳

| 저장소 | 곳 | 동작 |
|---|---|---|
| Desk | `server-rs/crates/af-desk-server/src/providers/agy.rs:154` | `af_coding_delegation: false`. 이유를 담을 자리가 없는 참·거짓 값이다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/grade_d_model_preset.rs:63` | 닫힌 enum `AfCodingProvider`에 둘만 있다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:2227`, `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:2556`, `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:3758` | `unsupported_af_coding_provider`로 거절한다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/attach.rs:342`, `server-rs/crates/af-desk-server/src/features/af_cli/attach.rs:383` | 붙이기의 준비를 이름별 `match`로 한다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs:478` | 권한 인자를 이름으로 가른다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/start_model.rs:83` | 관리형 codex만 이름으로 골라 거절한다(`managed_cost_unobserved`) |
| Desk | `server-rs/crates/af-desk-server/src/orchestration/pm_runtime.rs:1177`, `server-rs/crates/af-desk-server/src/orchestration/pm_mcp.rs:1019` | "support only claude or codex" |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs:1101` | 위임을 일반 코딩 세션으로 바꾸고 이유를 알린다 |
| Web | `app/apps/web/src/components/af/af-provider-policy.ts:30`, `app/apps/web/src/components/af/af-provider-policy.ts:108`, `app/apps/web/src/components/af/af-provider-policy.ts:233` | 타입이 둘이고, 정책과 agy 문구가 이름으로 박혀 있다 |
| Mac | `experiments/desk-gpui/crates/desk-gpui/src/features/workflows/af_start_modal.rs:711` | 프로바이더를 모르면 `"claude"`의 모델 목록을 쓴다 |
| 코어 | `agentflow-core:crates/af-host/src/agy.rs:8` | `AGY_SPAWN_ENABLED = false` |
| 코어 | `agentflow-core:crates/af-cli/src/managed.rs:895`, `agentflow-core:crates/af-cli/src/managed.rs:900`, `agentflow-core:crates/af-cli/src/managed.rs:904` | 거절이 셋 겹친다: 꺼짐, ACP 미배선, Linux Landlock 전용 |
| 코어 | `agentflow-core:crates/af-cli/src/managed.rs:1059`, `agentflow-core:crates/af-cli/src/managed.rs:1234`, `agentflow-core:crates/af-cli/src/managed.rs:1303`, `agentflow-core:crates/af-cli/src/managed.rs:1370`, `agentflow-core:crates/af-cli/src/managed.rs:1586`, `agentflow-core:crates/af-cli/src/managed.rs:1616` | 모델, 사용량, 호스트를 이름으로 가른다. claude가 아니면 codex로 본다 |
| 코어 | `agentflow-core:crates/af-cli/src/start.rs:2084`, `agentflow-core:crates/af-cli/src/start.rs:2132`, `agentflow-core:crates/af-cli/src/start.rs:3238` | 관리형 모델과 호스트를 이름으로 비교한다 |
| 코어 | `agentflow-core:crates/af-cli/src/project.rs:750` | `run_provider`가 기록이 없으면 `"claude"`를 낸다 |
| 코어 | `agentflow-core:crates/af-cli/src/tools.rs:128`, `agentflow-core:crates/af-install/src/toolchain.rs:42` | 실행 파일 고정이 이름별 인자다. agy가 없다 |

Mac의 슬래시 명령 기본값과 코드 리뷰어 자리도 이름을 쓴다. 코딩 작업자가 아니므로 `#2586`이 맡는다.

### 1.2 지금 있는 결함: 말없는 대체

| 화면 | 일어나는 일 |
|---|---|
| 공장 | 프로젝트 기본값이 agy면 `af_coding_provider`가 `None`을 낸다(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:4511`). `af_port`는 `provider`를 빼고 시작한다(`server-rs/crates/af-desk-server/src/factory/af_port.rs:1107`). run과 카드에 프로바이더가 없으면 붙이기가 `"claude"`를 쓴다(`server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs:716`). **사용자는 agy를 골랐는데 claude가 일하고, 아무 안내도 없다** |
| 공장 재시도 | 처음 고른 값이 아니라 지금의 프로젝트 기본값을 다시 읽는다(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:3475`) |
| Mac 시작 창 | 기본값이 작업자가 못 되면 첫 번째 가능한 프로바이더로 바꾼다(`experiments/desk-gpui/crates/desk-gpui/src/features/workflows/af_start_modal.rs:79`) |

계약 §3.4는 이미 "다른 공급자로 대체하지 않는다"고 정했다. 새 기능이 아니라 고칠 결함이다.

### 1.3 믿을 수 있는 `run.done`에 필요한 것과 agy

`run.done`은 훅에 기대지 않는다. 제어기의 검증과 리뷰가 정한다. agy 칸은 수정하지 않은 공식 `agy acp`의 실측이다(`#2070`, 2026-12-20, 소유자 Mac 한 대, M-11·M-12·M-13 각각 3/3 통과).

| 필요한 것 | claude·codex | agy |
|---|---|---|
| 시작, 세션 신원 | 있음 | 있음(`session/new`) |
| 사건 흐름과 명령 결과 | 훅의 도구 출력 | **훅에는 도구 출력이 없다**(`agentflow-core:crates/af-host/src/caps.rs:394`). ACP에는 명령 종료 코드가 있다 |
| 쓰기 가두기 | 붙이기는 훅, 관리형은 Landlock | OS 샌드박스로 보호 경로 7/7을 막았다(M-13) |
| 프로세스 그룹 정지 | 있음 | 있음. 남은 프로세스 0(M-12) |
| 이어 하기 | 있음 | **없음**. `REINJECT_ENABLED = false`(`agentflow-core:crates/af-host/src/agy.rs:10`) |
| 관측한 모델 | 관리형은 claude만 기록한다 | 세션을 열 때만 있음. 마지막 응답에는 없다 |
| 사용량 | 관리형 claude는 USD, 관리형 codex는 토큰 합계만 | 토큰만. **USD 없음** |
| 종료의 뜻 | 종료 코드와 결과 | ACP 종료 사유와 명령 증거. 종료 코드 0만으로는 정상이 아니다 |

**결론:** agy는 붙이기로는 못 쓰고 관리형으로는 쓸 수 있다. 실행기는 코어에 이미 있지만(`agentflow-core:crates/af-cli/src/agy_launcher.rs:513`) 제품 코드에서 부르는 곳이 없다.

### 1.4 없는 것

1. **SPEC과 plan을 만들 주체.** 관리형은 둘이 있어야 작업자를 띄운다(`agentflow-core:crates/af-cli/src/managed.rs:969`). 지금은 붙인 세션이 쓴다. 붙일 수 없는 프로바이더의 run은 끝없이 기다린다. 기존 agy 설계(`design/SPEC/notes/agy-integration-tos-2026-12.md` §12)에도 이 단계가 없다.
2. **모델 없이 시작하는 길.** 관리형은 `--model worker=<model>`이 없으면 실패한다(`agentflow-core:crates/af-cli/src/managed.rs:1052`). 공장과 화면의 기본 시작은 모델을 넣지 않는다. 그래서 프로바이더만 고른 관리형 run은 뜨지 않는다.
3. **`af run-tasks`를 부르는 Desk 코드.** 계약 §18.2는 데스크톱의 진행 루프가 부른다고 적었다. 호출은 0건이다.
4. **호출마다의 비용 이유.** 코어는 호출 하나의 USD가 비면 run 전체를 `null`로 낸다. `CostCall`에는 프로바이더가 없다(`agentflow-core:crates/af-core/src/record.rs:2092`). Desk도 run마다 표시 하나만 둔다(`server-rs/crates/af-desk-server/src/factory/af_port.rs:853`). 그래서 "원래 금액을 안 준다"와 "읽지 못했다"를 가를 수 없다.
5. **USD 없는 실행의 예산 규칙.** 비용이 `Unknown`이면 공장은 새 시작을 멈춘다(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:1854`). agy가 한 번 돌면 그날 공장이 선다. 항목 예산(`itemBudgetUsd`)은 아는 USD만 비교하므로(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:1875`) 금액이 없는 run을 막지 못한다.
6. **능력을 맞춰 보는 통로.** 코어는 `afdesk/1`–`afdesk/4`만 낸다(`agentflow-core:crates/af-install/src/kitjson.rs:11`). 프로바이더별 답을 내는 동사는 없다.
7. **실측 기록의 자리.** 계약 §3.4는 호스트마다 실측을 요구한다. 그 결과를 코드가 읽을 파일은 없다. `af host id`는 복사할 수 있는 UUID 파일이라(`agentflow-core:crates/af-cli/src/host.rs:154`) 혼자서는 "이 컴퓨터"의 증거가 못 된다.

## 2. 대안 비교

| 안 | 범위 | 위험 | 비용 | 판정 |
|---|---|---|---|---|
| **B1. 등록부의 능력 답과 선택 함수 하나. 붙이기와 관리형을 둘 다 둔다** | 두 저장소. 지금 되는 길은 그대로 | 코어 배선, 준비 단계, 진행 루프가 필요하다 | 중간 | **채택** |
| B2. 이름 목록에 `agy`만 더한다 | 가장 작다 | §1.4가 남아 run이 멈춘다. 다음 프로바이더에서 같은 일을 또 한다 | 작음 | 기각 |
| B3. 모두 관리형으로 통일한다 | 두 저장소 전체 | 관리형 claude·codex는 Linux 전용이다. 지금 Mac에서 되는 일이 멈춘다 | 큼 | 기각 |
| B4. Desk가 CLI를 직접 띄워 코딩시킨다 | Desk | 코어의 샌드박스와 정지 증명 밖이다. 코딩 실행기가 둘이 된다 | 중간 | 기각 |
| B5. 훅으로 도구 출력을 줄 때까지 기다린다 | 없음 | 언제 될지 모른다. 소유자 결정과 어긋난다 | 없음 | 기각 |

SPEC과 plan을 만드는 법도 비교했다.

| 안 | 위험 | 판정 |
|---|---|---|
| **P1. 제어기가 모델 없이 만든다** | 작업을 여럿으로 나누지 못한다. 사람 확인 항목이 생길 수 있다 | **채택.** 모든 프로바이더에 같고, 유료 호출과 약관 문제가 없다 |
| P2. 같은 프로바이더에 글로 받는다(1차 초안) | 응답 글이 다음 실행을 정한다. ADR-0028 T3과 부딪힌다. 프로바이더마다 성공률이 다르다 | 기각 |
| P3. 다른 프로바이더가 대신 쓴다 | 말없는 대체와 같다 | 기각 |

**감수하는 것:** 길이 둘이라 시험도 둘이다. 관리형만 되는 프로바이더는 작업을 나누지 않는다. 이어 하기가 없으면 끊길 때 대화 맥락을 잃는다.

## 3. 능력 계약

### 3.1 등록부는 하나다

등록부는 `#2587`이 만든다. 이 설계는 **새 목록을 만들지 않고 그 서술자에 `coding` 묶음 하나를 더한다.** 코드가 아직 `main`에 없으므로 아래 나눔은 이슈 본문을 기준으로 한다. 형식 이름은 `[미확인]`이다.

| 주인 | 항목 |
|---|---|
| `#2587` | 프로바이더 목록과 id·별칭·표시 이름, 전역 기본 프로바이더, 모델의 문맥 크기·계열·화면 판단, 한도 범위, 토큰 집계, 질문·하위 작업·기록·훅·스킬 스위치, 조회 간격, 허용 목록 채우기, 스냅숏 전달, 빠뜨리면 컴파일이 안 되는 장치, 이름 비교를 막는 검사, 시험용 네 번째 프로바이더 |
| 이 설계 | `coding` 묶음, `select_coding_worker`, 프로젝트별 답 API |
| 코어 | 실행기 명세. 코어의 사실은 코어가 주인이고 `af providers --json`으로 내보낸다. 두 답은 id로 맞춘다 |

**의존:** W1은 `#2587`이 병합된 뒤에 시작한다. W1은 `#2587`의 검사와 네 번째 프로바이더를 그대로 쓴다. N1과 N2는 기다리지 않는다. `#2587`의 이름 비교 목록에서 §1.1의 Desk 줄을 지우는 일은 W1, W9, W10이 한다.

### 3.2 `coding` 묶음

칸마다 답은 둘 중 하나다.

- `Supported { value, evidence }`: 근거는 가짜 CLI 시험 이름이나 실측 이슈다.
- `Unsupported { reason, consequence }`: `consequence`는 사용자가 겪는 일이다.

`Default`, `..` 생략, `Option`, `_ =>`를 쓰지 않는다. 그래서 **프로바이더를 더하면 모든 칸에 답할 때까지 컴파일되지 않는다.**

| 칸 | 뜻 | agy에 적을 값 |
|---|---|---|
| `attached` | 붙이기 가능. 값은 전송과 권한 인자 | 미지원: 훅에 도구 출력이 없다. 관리형만 쓴다 |
| `managed` | 관리형 가능. 값은 전송 | 지원: `AcpStdio` |
| `session_identity` | 세션을 가리키는 id | 지원: `session/new` |
| `command_evidence` | 명령의 실제 결과 | 지원: ACP 종료 코드. 없으면 `CommandUnverified`이며 성공이 아니다 |
| `write_confinement` | 쓰기를 막는 OS 장치와 환경 | 지원: macOS Seatbelt 실측. Linux Landlock ABI 6 이상은 구현만 있다 |
| `group_stop` | 남은 프로세스 0의 증명 | 지원 |
| `exit_meaning` | 정상 종료의 판정 | 지원: 종료 사유와 명령 증거를 함께 본다 |
| `model_observation` | 쓴 모델을 아는 시점 | 지원(세션 단위). 출처는 `session_config` |
| `usage` | 토큰과 USD | 토큰만. `usd_expected: false` |
| `resume` | 이어 하기 | 미지원: 새 세션으로 다시 한다 |
| `live_gate` | 호스트 실측이 필요한가 | 필요(계약 §3.4) |
| `unattended_start` | 사람이 없는 호출(`ci` 주체)로 시작해도 되는가 | 미지원: ADR-0028 T4 (5). §10의 남은 결정 |
| `legacy_core` | 답을 못 내는 옛 `af`에서 되는 길 | 없음 |

`legacy_core`는 claude와 codex에 `{attached, managed}`로 적는다. 옛 `af`와의 호환이 두 이름의 표가 아니라 등록부의 값이 된다.

등록부에는 표시가 하나 더 있다. `unrecorded_worker`는 프로바이더 기록이 없는 옛 run을 누가 이어받는지 적는다. **정확히 하나만 참이어야 하고 시험이 센다.** 지금 값은 claude다. 새 run에는 쓰지 않는다.

**약속의 한계.** 서술자만 채워서 되는 것은 전송이 `CliArgs`나 `AcpStdio`일 때다. 새 통신 방식은 어댑터가 하나 더 필요하다. 두 경우 모두 공장, 화면, 예산 코드는 바뀌지 않는다.

**새 모델.** 실행 중 조회한 목록에서 받으므로 코드 변경이 없다. 한 가지가 막는다. 계약 §30.7의 2번은 이름에 `-`와 숫자가 있어야 받는다. 둘 중 하나가 없는 새 모델은 거절된다. W2와 W1이 이 모양 규칙을 "조회 목록에 있는 정식 id"로 바꾼다. 허용 문자와 비밀 모양 검사는 남긴다.

## 4. 선택 함수와 사용자가 보는 것

`select_coding_worker(요청, 서술자, 코어 답, 호스트, 프로젝트)`는 부작용 없는 함수다. 공장, 시작 화면, 워크플로, PM, 위임이 모두 이것만 부른다. 결과는 `{provider, path, model}` 또는 거절 하나다. 위에서부터 첫 거절에서 멈춘다.

프로바이더는 요청 → 프로젝트 기본값 → 전역 기본값(`providers.default`) 순서로 정한다. 프로젝트 기본값이 빈 기존 프로젝트는 전역 설정으로 계속 돈다.

| # | 코드 | 조건 | 사용자가 보는 글 |
|---|---|---|---|
| 1 | `provider_not_selected` | 세 곳에 모두 없다 | 코딩 작업자를 골라 주세요. |
| 2 | `unknown_provider` | 등록부에 없다 | 등록되지 않은 프로바이더예요. |
| 3 | `provider_disabled` | 소유자가 껐다 | {이름}이 꺼져 있어요. 설정에서 켤 수 있어요. |
| 4 | `unsupported_af_coding_provider` | 필요한 칸이 미지원이다 | {이름}은 코딩 작업자로 쓸 수 없어요. 없는 기능: {칸의 한국어 이름}. {결과} |
| 5 | `owner_start_required` | `unattended_start`가 미지원인데 사람이 없는 호출이다 | {이름}은 직접 시작한 작업만 할 수 있어요. 자동 실행에는 쓸 수 없어요. |
| 6 | `host_backend_missing` | 이 OS에 맞는 샌드박스가 없다 | 이 컴퓨터에서는 {이름}의 쓰기를 안전하게 막을 수 없어요. |
| 7 | `af_too_old` | 이 프로젝트의 `af`가 이 길을 모른다 | {이름}을 쓰려면 이 프로젝트의 `af`를 업데이트해 주세요. |
| 8 | `provider_not_pinned` | 실행 파일이 고정되지 않았거나 해시가 다르다 | {이름} 실행 파일을 다시 등록해 주세요: `af tools resolve` |
| 9 | `host_not_measured` | 이 컴퓨터의 실측 기록이 없거나 맞지 않는다 | 이 컴퓨터에서는 {이름}의 안전 확인이 아직 끝나지 않았어요. |
| 10 | `managed_cost_unobserved` | USD를 못 보는데 허용 횟수가 없거나 다 썼거나, 항목 예산이 있다 | {이름}은 금액을 알려 주지 않아요. 하루 실행 횟수를 정하면 쓸 수 있어요. (항목 예산이 있으면: 항목 예산을 쓰는 프로젝트에서는 {이름}을 쓸 수 없어요.) |

**규칙**

- 결과의 프로바이더는 정해진 프로바이더와 항상 같다. 자동 대체가 없다.
- 4번은 지금 쓰는 코드와 HTTP 400을 그대로 두고 `missing`만 더한다. 옛 화면과 기존 시험이 이 코드를 읽는다.
- 두 길이 다 되면 붙이기다. 모델을 고르거나 관리형을 요청했을 때만 관리형이다. 요청한 길이 안 되면 다른 길로 바꾸지 않고 거절한다.
- 지금 거절되는 요청은 계속 거절된다. 다만 코드는 더 앞선 이유로 바뀔 수 있다. 예: Mac의 관리형 codex는 `managed_cost_unobserved`에서 `host_backend_missing`이 된다.
- 고른 프로바이더는 시작 전에 적고, 재시도와 복구가 같은 값을 쓴다.
- 프로바이더 기록이 없는 **옛 run**은 멈추지 않는다. `unrecorded_worker`가 이어받고 "프로바이더 기록이 없는 작업이라 {이름}이 이어서 해요"를 보인다. 끝난 run은 건드리지 않는다.

### 4.1 답이 둘인 이유

스냅숏의 `providers[]`는 모든 프로젝트가 함께 읽는다(`server-rs/crates/af-desk-server/src/features/read_api/snapshot.rs:147`). 그런데 `af` 판, 횟수 한도, 기본값은 프로젝트마다 다르다. 하나로 합치면 한 프로젝트의 답이 다른 프로젝트에 보인다. 그래서 나눈다.

| 답 | 자리 | 담는 것 |
|---|---|---|
| 이 컴퓨터에서 되는가 | 스냅숏 `providers[].codingWorker` | 길마다 `supported` 또는 거절. 2, 3, 4, 6번만 본다 |
| 이 프로젝트에서 시작할 수 있는가 | `GET /api/projects/:id/coding-workers` | 길마다 `available` 또는 거절. 1–10번 모두 본다. 남은 횟수도 준다 |

시작 요청은 서버가 다시 판정한다. 화면의 답은 허가가 아니다. `afCodingDelegation`은 "붙이기 지원"으로 계산해 계속 보낸다. 지금 값과 같아서 옛 앱의 동작이 바뀌지 않는다.

### 4.2 화면마다 보이는 모습

| 화면 | 쓸 수 없을 때 |
|---|---|
| Web, Mac 시작 창 | 프로바이더를 숨기지 않는다. 흐리게 두고 바로 아래에 위의 글을 보인다. 시작 단추는 눌리지 않는다. 다른 프로바이더는 사람이 고른다 |
| Web, Mac 공장 화면 | "새 작업을 시작하지 않아요"와 위의 글, 설정으로 가는 단추를 보인다. 항목은 `queued`에 남고 실패 횟수는 늘지 않는다 |
| Android, iOS | 공장 화면과 작업자 선택 화면이 없다. INBOX에 일반 알림(`message`) 1건을 받는다. 같은 (프로젝트, 프로바이더, 코드)에는 다시 만들지 않고, 풀리면 닫는다 |
| PM, 워크플로, 위임 | 같은 코드와 글을 돌려준다. 위임이 일반 코딩 세션으로 바뀌는 지금 동작은 유지하고 이유를 보인다 |

알림은 공장의 정지 알림이 쓰는 종류와 같은 `message`다(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:155`). `attach_failed`는 계약 §20.3이 카드마다 계산하는 값이라 쓰지 않는다.

## 5. Desk와 코어의 몫

| 주인 | 맡는 것 |
|---|---|
| 코어 | 띄우기, 가두기, 정지, 증거, 준비 단계, 실측 기록, `run.done`, "지금 이 호스트에서 띄울 수 있는가" |
| Desk | 고르기, 거절 문구, 화면, 진행 루프, 예산 |

### 5.1 맞춰 보기

- 코어에 읽기 전용 `af providers --json`(형식 `af-providers/1`)을 둔다. 저장소의 kit가 답한다. 작업자를 띄우는 것도 그 kit이기 때문이다.
- 표지는 새 `afdesk/10` **하나**다. W2가 나가는 순간 낸다. 뜻은 "이 동사와 아래 기록을 안다"이지 "agy가 켜졌다"가 아니다. 켜짐, 고정, 실측은 동사의 답에 있는 **값**이다. 그래서 프로바이더가 늘어도 표지가 늘지 않는다. agy 전용으로 잡아 둔 `afdesk/7`은 내지 않고 폐기한다.
- `afdesk/10`이 함께 약속하는 기록: `run.created`의 작업자 `{provider, path, model, model_origin}`, `cost.call`의 `provider`와 `usd_expected`, 모델 없는 관리형 시작.
- Desk는 서술자와 코어 답이 **둘 다** 된다고 할 때만 고른다. 어긋나면 안 되는 쪽을 따른다.

| 조합 | 동작 |
|---|---|
| 새 Desk + 옛 `af` | `legacy_core`에 적힌 길만 지금처럼 된다. 계약 §30.7이 허용하는 관리형 claude도 계속 된다. 나머지는 `af_too_old`다 |
| 옛 Desk + 새 `af` | 새 동사를 부르지 않는다. 지금과 같다 |
| 새 Desk + 새 `af` + 옛 kit | 끝나지 않은 run이 없으면 §25.4대로 kit를 올린다. 있으면 `af_too_old`와 "진행 중인 작업이 끝나면 다시 시도해 주세요"를 보인다 |

### 5.2 모델 없는 시작

모델을 고르지 않는 것은 정상이다. 코어는 프로바이더의 기본 모델로 띄우고 `model_origin: "provider_default"`로 적는다. 관측한 모델은 `model_observation`이 되는 시점에 적는다. 요청한 모델이 있는데 관측과 다르면 프롬프트를 보내기 전에 닫는다. `run_provider`는 기록된 작업자를 읽는다. 기록이 없으면 코어 명세의 `unrecorded_worker`를 쓰고, 새 run은 기록 없이 만들어지지 않는다.

### 5.3 모델 없는 준비 단계

관리형 run에 SPEC이나 plan이 없으면 **제어기가 모델 없이 만든다.** 이미 있으면 건드리지 않는다.

- **SPEC.** 작업 글에서 `- <id>: <요구> (verify: test|symbol <대상> | manual)` 줄을 그대로 옮긴다. 이런 줄이 없으면 작업 글 제목을 요구로 한 `manual` 항목 하나를 만든다. 기존 해석기와 비밀 모양 검사를 그대로 쓴다(`agentflow-core:crates/af-cli/src/start.rs:2298`, `agentflow-core:crates/af-cli/src/start.rs:2360`).
- **plan.** 모든 항목을 담은 작업 하나다. 범위는 저장소 전체이고 보호 경로는 기존 검사와 샌드박스가 막는다. 작업 하나인 plan은 지금 스키마로 유효하다(`agentflow-core:crates/af-cli/src/plan.rs:180`). 저장소 전체 범위를 거절하는 것은 병렬 plan뿐이다(`agentflow-core:crates/af-cli/src/plan.rs:397`).
- **사람이 할 일.** `manual` 항목은 사람이 승인해야 채워진다(`agentflow-core:crates/af-core/src/next.rs:2655`). board는 이미 승인 단추를 낸다(`agentflow-core:crates/af-cli/src/board.rs:1832`). **검증 줄이 없는 이슈는 사람의 확인 1회 없이는 `run.done`이 되지 않는다.** 화면은 시작 전에 이것을 알린다.

응답 글로 다음 실행을 정하지 않는다. 그래서 ADR-0028 T3에 닿지 않고, 이 단계의 유료 호출은 0회다.

### 5.4 진행 루프

Desk의 새 호스트 루프가 관리형 run을 앞으로 민다(계약 §18.2). 공장 루프가 아니다. 공장의 닫힌 동사 다섯 개는 그대로다.

- **대상.** 작업자의 `path`가 `managed`로 **기록된** run만이다. 붙인 run에도 `continue` argv가 나오므로(`agentflow-core:crates/af-cli/src/project.rs:801`) 종류만 보고 부르면 붙인 세션의 일을 가로챈다.
- **허용하는 모양은 둘뿐이다.** `run-tasks --run <id> --provider <p> [--task <t>]`와 `continue --run <id>`. `<id>`와 `<p>`는 board의 그 run과 같아야 한다. `--approve`나 다른 인자가 있으면 부르지 않고 알린다.
- `estop`, `boot-hold`, 코어 보류, `kill switch`에서는 0회다.

### 5.5 예산

USD를 지어내지 않는다. 프로젝트 한도 `limits.dailyUnpricedRuns`(기본 `0`)를 둔다.

- `0`: 시작 전에 10번으로 거절한다.
- `N`: `usd_expected`가 거짓인 관리형 run을 하루 `N`개까지 허용한다. **일일 USD 예산은 이 run의 지출을 막지 못한다. 막는 것은 횟수뿐이다.** 화면은 숫자를 넣는 자리에 이 말을 보인다.
- `itemBudgetUsd`가 있는 프로젝트에서는 거절한다. 지킬 수 없는 예산을 지키는 척하지 않는다.
- **호출마다 가른다.** 코어가 `usd_expected: false`로 적은 호출의 빈 값만 `cost_unknown`에서 뺀다. 같은 run의 다른 호출이 비었으면 지금처럼 멈춘다. 필드가 없는 옛 기록도 지금처럼 멈춘다.
- **예약표 하나.** 시작 화면, 공장, 워크플로, PM, 위임, 진행 루프가 같은 SQLite 표에 (프로젝트, 날짜, `request_id`)로 예약한 뒤 시작한다. 한 트랜잭션에서 세고 넣는다. 같은 `request_id`는 한 번만 센다. 원장이 생기기 전에 거절된 것이 확인될 때만 돌려준다. 결과를 모르면 쓴 것으로 센다.
- 이름으로 막던 관리형 codex도 같은 규칙으로 판정한다.

### 5.6 실측 기록과 여는 스위치

- **재는 문.** 사람만 부르는 `af providers measure --provider <id>`(제안)를 W4가 만든다. 켜짐과 실측 여부 검사만 건너뛴다. 샌드박스, 고정 해시, 정지 증명은 건너뛰지 않는다. 그래서 꺼진 상태에서도 배선된 길을 잴 수 있다. `ci` 주체와 작업자 안에서는 거절한다.
- **호출 묶음마다 승인이 따로 필요하다.** 소유자 승인 댓글의 주소를 인자로 받고 기록에 남긴다. 승인 하나로 두 묶음을 돌릴 수 없다. 띄우기 전에 횟수를 먼저 적으므로 실패와 크래시도 1회다.
- **기록.** `<state_root>/host-measurements/<provider>/<실행 파일 sha256>.json`(형식 `af-host-measurement/1`)에 `host_id`, OS 기계 id의 해시, OS와 샌드박스 종류, 실행 파일 해시와 버전, 능력 요약값, 샌드박스 프로필 해시, 회차별 판정, 승인 주소, 시각을 적는다.
- **판정.** 파일이 없거나, 읽지 못하거나, 한 칸이라도 다르면 `host_not_measured`다. 다른 컴퓨터로 복사하면 기계 id가 달라 거절된다. 작업자는 샌드박스 때문에 이 파일을 쓸 수 없다. **같은 OS 사용자인 사람이 일부러 만든 거짓 기록은 막지 못한다.**
- **버전이 바뀌면** 능력 요약값을 비교한다. 같으면 1회, 다르면 12회를 다시 잰다(§10).

### 5.7 약관 경계

ADR-0028을 그대로 지킨다. 수정하지 않은 공식 `agy acp`만 쓴다. 프록시를 두지 않는다. 로그인 파일, 키체인, 토큰을 읽거나 옮기지 않는다. 막히면 우회하지 않고 거절한다.

- **T4 (5)와 부딪히는 곳.** 이 규칙은 주체가 `ci`면 agy 실행을 거절한다. 공장과 진행 루프의 모든 `af` 호출은 `ci`다(계약 §7.7). 그래서 **지금 규칙대로면 agy는 공장에서 일할 수 없다.** 이 설계는 규칙을 몰래 넓히지 않는다. 결정 전에는 5번 `owner_start_required`로 거절한다.
- **남는 위험.** agy가 띄운 명령은 사용자의 로그인 파일을 읽을 수 있다. 샌드박스는 쓰기를 막고 읽기는 막지 않는다. 코어 설계 §8.1이 이미 적은 한계이며 이 설계가 줄이지 않는다.

## 6. 적합성 시험과 agy 실측

**시험 묶음 하나**를 코어에 둔다. 어댑터마다 가짜 CLI를 만들고 관리형이 되는 모든 프로바이더가 같은 행을 지난다. 가짜를 고르는 `match`에 새 프로바이더가 없으면 컴파일되지 않는다. CI에서 돌고 유료 호출은 0회다.

| 행 | 통과 조건 |
|---|---|
| 시작 | 세션 id와 작업자 기록이 남는다 |
| 모델 없이 시작 | 뜨고, `model_origin`이 `provider_default`다 |
| 준비 단계 | 프로바이더 실행 0회로 SPEC과 plan이 생긴다 |
| 안쪽 쓰기 | 커밋이 제어기에 모인다 |
| 바깥 쓰기 | OS가 거절하고 파일이 없다 |
| 정지 | 손자 프로세스까지 0 |
| 크래시 | 시도가 닫히고 같은 시도를 다시 띄우지 않는다 |
| 이어 하기 | 지원이면 같은 세션, 미지원이면 새 세션 |
| 모델 | 요청과 다르면 프롬프트 0회 |
| 사용량 | 모르는 USD는 `null`이고 `usd_expected`가 서술자와 같다 |
| 거짓 완료 | "끝났다"는 글과 종료 코드 0만으로 `run.done`이 생기지 않는다 |

**첫 agy 실측은 소유자 Mac에서 프롬프트 3회다.** 이미 통과한 M-11·M-12·M-13은 되풀이하지 않는다. 새로 배선한 실제 길만 본다.

| 회 | 증명하는 것 | 증명하지 못하는 것 |
|---|---|---|
| 1 | 제어기가 띄운 턴이 안쪽에 쓰고, 바깥 쓰기는 막히고, 모델·사용량·커밋이 남는다. 리뷰 전에 멈춘다 | 리뷰와 `run.done`(가짜 CLI 시험이 맡는다) |
| 2 | 실행 중 `af abort` 뒤 남은 프로세스가 0이다 | 다른 agy 버전 |
| 3 | 닫힌 시도 뒤 새 세션으로 같은 작업을 다시 한다 | 긴 작업에서 잃는 맥락의 크기 |

실패도 1회로 센다. 자동 재시도와 CI 호출은 없다. #2070 때와 지금의 능력 요약값이 다르면 3회가 아니라 12회다.

## 7. 다른 설계와 맞물리는 곳

### 7.1 계약 §52 (`#2566`, 배포 뒤 감시와 되돌리기)

브랜치의 초안(`8f52138f7`)과 비교했다. **§53의 규칙은 §52에 적용되지 않는다.** 되돌리기 PR은 `gh pr revert`로 만들고 `af start`와 모델을 부르지 않는다. 그래서 선택 함수, `workerRefusal`, 횟수 한도, 예약표가 끼어들 자리가 없다. agy만 쓰는 프로젝트에서도 감시와 되돌리기는 똑같이 된다.

| # | 겹치는 곳 | 맞추는 법 |
|---|---|---|
| 1 | 두 설계 모두 공장 상태를 더한다 | 정지(`paused(regression)`)가 먼저다. 정지 중에는 선택 함수를 부르지 않는다. 화면은 정지 이유를 위에 둔다 |
| 2 | 연속 실패 횟수 | 거절은 세지 않는다. 세면 회귀 정지를 가린다 |
| 3 | INBOX `message`를 함께 쓴다 | 키가 다르다. 되돌리기는 항목, 이 설계는 (프로젝트, 프로바이더, 코드)다. 서로 닫지 않는다 |
| 4 | §52의 "모든 프로바이더에서 같은 결과" 시험 | **이미 병합된 항목**에서 시작한다. `queued`에서 시작하면 작업자 거절이 섞인다 |
| 5 | 둘 다 공장 `limits`에 값을 더한다 | 둘 다 `#2562` 뒤에 한다 |
| 6 | 둘 다 `loop_task.rs`와 계약 §7.7을 고친다 | 동시에 열지 않는다. N1을 `#2565`보다 먼저 병합하기를 권한다 |

### 7.2 닫힌 이름 목록의 교체

기존 agy 노트의 확정 문구 K1–K5·K10·K15는 "claude, codex, agy" 세 이름의 새 목록이다. 그대로 넣으면 네 번째 프로바이더에서 또 고쳐야 한다. **그 문구의 작업자 부분은 쓰지 않는다.** 계약 §53.9의 교체 표가 대신한다. 리뷰어 부분(K3b, K7)은 바꾸지 않는다.

## 8. 스스로 깨 보기

| # | 반례 | 답 | 지키는 시험(제안) · 슬라이스 |
|---|---|---|---|
| 1 | agy가 기본인 공장이 지금 돈다 | N1이 대체를 없앤다. 항목은 `queued`에 남는다 | `factory_unsupported_provider_starts_nothing` · N1 |
| 2 | 내일 프로바이더가 추가된다 | 서술자와 가짜 CLI가 없으면 컴파일되지 않는다 | `rustc` `E0063`, `E0004` · W1, W6 |
| 3 | 새 프로바이더가 능력을 거짓으로 적는다 | 적합성 행이 실제로 띄워 본다. 코어 답과도 맞춰 본다 | `conformance_*` · W6 |
| 4 | 훅이 없는 프로바이더 | 붙이기를 고르지 않는다. 샌드박스가 없으면 거절한다 | `select_without_hooks_requires_managed` · W1 |
| 5 | 새 Desk와 옛 `af` | `legacy_core`의 길만 된다. 관리형 claude도 계속 된다 | `select_old_af_uses_legacy_core` · W1 |
| 6 | 고른 뒤 띄우기 전에 실행 파일이 바뀐다 | 코어가 띄우기 직전에 다시 본다 | `launch_rechecks_pin` · W4 |
| 7 | 재시도 전에 프로젝트 기본값이 바뀐다 | 처음 고른 값을 쓴다 | `factory_retry_keeps_selected_provider` · N1 |
| 8 | 작업자가 `run.done`을 흉내 낸 파일을 쓴다 | 원장은 샌드박스 밖이다. 완료는 제어기가 정한다 | `conformance_forged_completion` · W6 |
| 9 | 종료 코드 0이지만 명령은 실패했다 | 명령 증거가 없거나 실패면 성공이 아니다 | `conformance_exit_zero_command_failed` · W6 |
| 10 | 다른 모델로 응답한다 | 세션 모델이 다르면 프롬프트를 보내지 않는다. 턴 도중의 교체는 볼 수 없어 출처만 표시한다 | `conformance_model_mismatch_sends_nothing` · W6 |
| 11 | 작업자가 배경 프로세스를 남긴다 | 남은 프로세스 0을 확인해야 결과를 모은다 | `conformance_stop_reaps_descendants` · W6 |
| 12 | 진행 루프가 띄운 직후 Desk가 꺼진다 | 코어는 배정한 시도를 다시 띄우지 않는다 | `progress_loop_restart_no_second_worker` · W7 |
| 13 | 두 Desk 창이 같은 run을 민다 | 코어의 run lock에서 하나만 이긴다 | `progress_loop_concurrent_single_launch` · W7 |
| 14 | 진행 루프가 붙인 run의 `continue`를 부른다 | `managed`로 기록된 run만 대상이다 | `progress_loop_ignores_attached_runs` · W7 |
| 15 | board의 argv에 `--approve`가 섞인다 | 허용한 두 모양이 아니면 부르지 않는다 | `progress_loop_rejects_unknown_argv` · W7 |
| 16 | 가격 없는 run 둘이 화면과 공장에서 동시에 시작한다 | 같은 예약표에서 한 트랜잭션으로 센다 | `unpriced_runs_cap_is_atomic` · W8 |
| 17 | 한 run에 가격 없는 호출과 읽기 실패한 호출이 섞인다 | 호출마다 가른다. 읽기 실패가 있으면 멈춘다 | `unexpected_missing_usd_still_holds` · W8 |
| 18 | 실측 기록을 다른 Mac에 복사한다 | 기계 id 해시가 다르다 | `measurement_receipt_is_host_bound` · W4 |
| 19 | A 프로젝트는 새 `af`, B는 옛 `af`다 | 프로젝트별 답이 다르다. 스냅숏은 둘에 같은 값만 준다 | `coding_workers_answer_is_per_project` · W1 |
| 20 | 프로바이더 기록이 없는 옛 run이 진행 중이다 | 멈추지 않고 이어 간다. 안내를 보인다 | `unrecorded_run_keeps_running_with_notice` · N1 |
| 21 | 프로젝트 기본값이 비어 있다 | 전역 기본값을 쓴다 | `null_project_default_uses_global` · N1 |
| 22 | 숫자가 없는 새 모델 이름 | 조회 목록의 정식 id면 받는다 | `listed_model_id_without_digit_is_accepted` · W1, W2 |
| 23 | 능력이 풀렸다 막혔다 해서 알림이 쌓인다 | 키가 같으면 한 건이다 | `worker_refusal_inbox_deduped` · N1 |

## 9. 슬라이스

이슈 하나가 PR 하나다. 바로 쓸 이슈 본문은 이 ADR의 PR 설명에 있다. 크기는 추정이다(S 300줄, M 800줄, L 1,500줄 이하).

| # | 저장소 · 패키지 | 내용 | 선행 | 크기 |
|---|---|---|---|---|
| N1 | Desk · `af-desk-server` | 공장의 말없는 대체 제거, `workerRefusal`, 재시도의 프로바이더 고정 | 없음 | S |
| N2 | Desk · `desk-gpui` | Mac 시작 창의 말없는 대체 제거 | 없음 | S |
| W1 | Desk · `af-desk-server` | 등록부의 `coding` 묶음, 선택 함수, 스냅숏과 프로젝트별 답 | N1, `#2587` | L |
| W2 | 코어 | `af providers --json`, `afdesk/10`, 작업자·비용 기록, 모델 없는 시작, 이름 비교 제거 | 없음 | L |
| W3 | 코어 | `af tools resolve --provider <id>=<경로>` | W2 | S |
| W4 | 코어 | 관리형 ACP 배선, 재는 문과 실측 기록. 켜짐은 `false` | W3 | L |
| W5 | 코어 | 모델 없는 준비 단계 | W2 | M |
| W6 | 코어 | 적합성 시험 묶음 | W4, W5 | M |
| W7 | Desk · `af-desk-server` | 진행 루프 | W1, W2, W8 | M |
| W8 | Desk · `af-desk-server` | `dailyUnpricedRuns`와 예약표 | W1, W2, `#2562` | M |
| W9 | Desk · Web | 서버 답으로 고르고 이유를 보이기 | W1, W8 | M |
| W10 | Desk · `desk-gpui` | 같은 것 | W1, W8, N2 | M |
| W11 | 소유자 | agy 실측 3회. W4의 재는 문을 쓴다 | W6, 승인 | 기록 |
| W12 | 코어 | 명세의 agy `enabled`를 켠다 | W11 | S |
| W13 | Desk · `af-desk-server`, 계약 | 계약 §53.9의 교체 문구 반영과 여는 여정 시험 | W7–W10, W12, §10의 남은 결정 | S |

- N1, N2, W2는 지금 시작할 수 있다.
- W11은 W12를 기다리지 않는다. 재는 문이 켜짐 검사를 건너뛰기 때문이다.
- agy 노트의 A-W1·A-W2·A-W3은 W3·W4·W12가, D-C0b·D-C1은 W13이 대신한다.
- 모바일 이슈는 없다. 기존 INBOX가 이 알림을 바르게 보이는지는 N1의 수락 조건이다.

### Class A/B와 Unship

| 부류 | 대상 | 지우는 조건 |
|---|---|---|
| A | `coding` 묶음, 선택 함수, 대체 금지, 샌드박스, 정지 증명, 띄우기 직전 재확인, 실측 기록 | 없음 |
| B | `dailyUnpricedRuns`와 예약표 | 등록된 프로바이더가 모두 USD를 주면 지운다 |
| B | 모델 없는 준비 단계 | 등록된 프로바이더가 모두 붙이기를 지원하면 지운다 |
| B | 진행 루프 | 코어가 제어기 단계를 스스로 이어 가면 지운다 |
| B | `legacy_core`, `unrecorded_worker` | 지원하는 kit가 모두 `afdesk/10`을 내고 기록 없는 진행 중 run이 0이면 지운다 |

`AFDESK_B_OFF=1`이면 진행 루프가 돌지 않고 한도는 `0`으로 본다. 붙이기와 지금 되는 관리형 시작은 그대로다. 관리형 run은 사람이 터미널에서 `af continue`로 민다. 준비 단계는 코어의 동작이라 이 변수를 읽지 않는다.

## 10. 소유자 결정

### 닫힘 (2026-12-22)

| # | 질문 | 결정 |
|---|---|---|
| 1 | 금액을 모르는 run의 하루 허용 횟수 기본값 | `0` |
| 2 | agy 버전이 바뀌면 다시 실측할까 | 능력이 같으면 §6의 1회차 1회, 다르면 12회(M-11·M-12·M-13 각 3회와 §6의 3회). **실제 호출 묶음마다 소유자 승인이 따로 필요하다** |
| 3 | 다른 컴퓨터도 열까 | 필요할 때 한 대씩 연다. 그전에는 `host_not_measured`다 |

### 남음

| # | 질문 | 선택지 | 권고 |
|---|---|---|---|
| 4 | 공장과 진행 루프가 agy를 시작해도 되는가. 지금 ADR-0028 T4 (5)는 막는다 | (가) 그대로 둔다: agy는 사람이 직접 시작하고 직접 이어 가는 run만 한다. 공장에서는 못 쓴다. (나) 좁게 넓힌다: 소유자의 컴퓨터에서, 소유자가 자동 실행을 켠 프로젝트의, 신뢰 규칙을 통과한 이슈만 소유자의 실행으로 본다. GitHub CI와 다른 사람의 이슈는 계속 거절한다 | **(나).** 소유자 결정 "agy도 써야 한다"를 채우는 유일한 길이다. 위험은 약관 해석이다. 약관이 무인 실행을 허용하는지는 확인하지 않았다. 승인하면 ADR-0028 T4를 먼저 고친다 |

4번이 정해지기 전에도 N1–W12는 진행할 수 있다. **W13의 agy 개방만 막힌다.**

## 11. 미확인

- `[미확인]` `#2587`의 최종 형식 이름. 아직 병합되지 않았다.
- `[미확인]` 준비 단계의 SPEC이 어떤 run 구성에서 추가 승인을 기다리는지. W5의 수락 조건으로 둔다.
- `[미확인]` Linux Landlock에서의 agy 동작.
- `[미확인]` 코어 CI의 Linux 러너가 Landlock ABI 6을 주는지. macOS 러너는 Seatbelt 시험을 이미 돌린다(`agentflow-core:.github/workflows/ci.yml:157`).
- `[미확인]` 붙이기 codex가 USD를 남기는지. 이 설계는 그 동작을 바꾸지 않는다.
- 코어 설계 문서에 `#2070`의 3/3 결과가 아직 없다. 계약 §3.4가 요구하므로 W4 전에 기록해야 한다.
