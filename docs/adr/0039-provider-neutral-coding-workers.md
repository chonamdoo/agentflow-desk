# ADR-0039: 프로바이더 중립 코딩 작업자 — 능력으로 고르고, 못 쓰면 바꾸지 않고 이유를 보인다

- **상태**: 제안 (Proposed). 방향은 2026-12-22 소유자가 정했다. §10의 결정 3개는 답을 기다린다.
- **날짜**: 2026-12-22
- **기준 커밋**: agentflow-desk `0fd53b98f`, agentflow-core `7c8e505b`
- **적용 범위**: `docs/adr/`, `design/SPEC/CONTRACTS.md`(§3.4·§7.7·§14·§18.2·§52). 제품 코드 0줄
- **관련 ADR**: [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md)(C-2), [`ADR-0013`](0013-provider-adapter-interface-and-registry.md), [`ADR-0028`](0028-agy-first-class-provider-and-terms-boundary.md)
- **관련 이슈**: `#2564`(이 일을 "별도 작업"으로 나눈 에픽), `#2070`(agy 실측), `#2562`(공장 설정 저장)

**소유자 결정(2026-12-22):** "agy도 써야 하고, 추가되는 모델도 같이 되어야 한다."

**결정 한 줄:** 코딩 작업자는 서술자의 능력 답과 선택 함수 하나로 고른다. agy는 `af`가 띄우는 관리형 작업자로 연다. 쓸 수 없으면 다른 프로바이더로 바꾸지 않고 빠진 능력을 화면에 보인다.

**범위 밖:** 병합된 변경의 되돌리기는 `#2564`(`#2565`–`#2578`)가 맡는다. 이 문서는 §7에서 두 설계가 맞물리는지만 본다. 리뷰어로서의 agy는 `afdesk/8`이 따로 다룬다.

용어 둘을 끝까지 쓴다. **붙이기**(attached)는 Desk가 워크트리에 CLI 세션을 붙이는 길이다. **관리형**(managed)은 `af run-tasks`가 작업자를 직접 띄우고 OS 샌드박스(운영체제가 쓰기를 막는 장치)로 가두는 길이다.

---

## 1. 확인한 사실

코드 읽기로 확인했다. 줄 번호는 기준 커밋의 것이다.

### 1.1 코딩 작업자를 claude·codex로 묶는 곳

| 저장소 | 곳 | 동작 |
|---|---|---|
| Desk | `server-rs/crates/af-desk-server/src/providers/agy.rs:154` | `af_coding_delegation: false`. 이유를 담을 자리가 없는 참·거짓 값이다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/grade_d_model_preset.rs:63` | 닫힌 enum `AfCodingProvider`에 둘만 있다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:2227`, `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:2556` | `unsupported_af_coding_provider`로 거절한다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/attach.rs:342`, `server-rs/crates/af-desk-server/src/features/af_cli/attach.rs:380` | 붙이기에서 agy와 ACP 전송을 거절한다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs:478` | 권한 인자를 프로바이더 이름으로 가른다 |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/start_model.rs:79` | 관리형 codex만 이름으로 골라 거절한다(`managed_cost_unobserved`) |
| Desk | `server-rs/crates/af-desk-server/src/orchestration/pm_runtime.rs:1177`, `server-rs/crates/af-desk-server/src/orchestration/pm_mcp.rs:1019` | "support only claude or codex" |
| Desk | `server-rs/crates/af-desk-server/src/features/af_cli/delegation.rs:1101` | 위임을 일반 코딩 세션으로 바꾸고 이유를 알린다 |
| Web | `app/apps/web/src/components/af/af-provider-policy.ts:30`, `app/apps/web/src/components/af/af-provider-policy.ts:233` | 타입이 둘이고, agy 문구가 이름으로 박혀 있다 |
| 코어 | `agentflow-core:crates/af-host/src/agy.rs:8` | `AGY_SPAWN_ENABLED = false` |
| 코어 | `agentflow-core:crates/af-cli/src/managed.rs:895`, `agentflow-core:crates/af-cli/src/managed.rs:900`, `agentflow-core:crates/af-cli/src/managed.rs:904` | 거절이 셋 겹친다: 꺼짐, ACP 미배선, Linux Landlock 전용 |
| 코어 | `agentflow-core:crates/af-cli/src/managed.rs:1059`, `agentflow-core:crates/af-cli/src/managed.rs:1586`, `agentflow-core:crates/af-cli/src/managed.rs:1616` | 모델, 사용량, 호스트를 이름으로 가른다. claude가 아니면 전부 codex로 본다 |
| 코어 | `agentflow-core:crates/af-cli/src/start.rs:2132` | 관리형 모델의 앞부분을 `"claude" \| "codex"`로 비교한다 |
| 코어 | `agentflow-core:crates/af-cli/src/tools.rs:128`, `agentflow-core:crates/af-install/src/toolchain.rs:42` | 실행 파일 고정에 agy가 없다 |

코어의 `--provider` 검사는 이미 실행기 명세를 읽는다(`agentflow-core:crates/af-cli/src/control.rs:78`). 이 부분은 상수가 켜지면 저절로 열린다.

### 1.2 지금 있는 결함: 말없는 대체

| 화면 | 일어나는 일 |
|---|---|
| 공장 | 프로젝트 기본값이 agy면 `af_coding_provider`가 `None`을 낸다(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:4511`). `af_port`는 `provider`를 빼고 시작한다(`server-rs/crates/af-desk-server/src/factory/af_port.rs:1107`). run과 카드에 프로바이더가 없으면 붙이기가 `"claude"`를 쓴다(`server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs:716`). **사용자는 agy를 골랐는데 claude가 일하고, 아무 안내도 없다** |
| Mac 시작 창 | 기본값이 작업자가 못 되면 첫 번째 가능한 프로바이더로 바꾼다(`experiments/desk-gpui/crates/desk-gpui/src/features/workflows/af_start_modal.rs:79`) |

계약 §3.4는 이미 "다른 공급자로 대체하지 않는다"고 정했다. 그래서 이것은 새 기능이 아니라 고칠 결함이다. 실행으로 재현하지는 않았다.

### 1.3 믿을 수 있는 `run.done`에 필요한 것과 agy

`run.done`은 훅에 기대지 않는다. 제어기의 검증과 리뷰가 정한다. 작업자는 아래를 주면 된다. agy 칸은 수정하지 않은 공식 `agy acp`의 실측이다(`#2070`, 2026-12-20, 소유자 Mac 한 대, M-11·M-12·M-13 각각 3/3 통과).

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

1. **SPEC과 plan을 쓸 주체.** 관리형은 SPEC과 plan이 있어야 작업자를 띄운다(`agentflow-core:crates/af-cli/src/managed.rs:969`). 지금은 붙인 세션이 둘을 쓴다. agy는 붙일 수 없으므로 ACP만 배선하면 run이 끝없이 기다린다. 기존 agy 설계의 슬라이스(`design/SPEC/notes/agy-integration-tos-2026-12.md` §12)에도 이 단계가 없다.
2. **`af run-tasks`를 부르는 Desk 코드.** 계약 §18.2는 데스크톱의 진행 루프가 부른다고 적었다. 호출은 0건이다.
3. **USD 없는 실행의 예산 규칙.** 비용이 `Unknown`이면 공장은 새 시작을 멈춘다(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:1854`). 무인 시작에는 양의 일일 예산이 필수다(계약 §7.7). 그래서 agy가 한 번 돌면 그날 공장이 선다.
4. **능력을 맞춰 보는 통로.** 코어는 `afdesk/1`–`afdesk/4`만 낸다(`agentflow-core:crates/af-install/src/kitjson.rs:11`). 프로바이더별 답을 내는 동사는 없다.

## 2. 대안 비교

| 안 | 범위 | 위험 | 비용 | 판정 |
|---|---|---|---|---|
| **B1. 능력 계약과 선택 함수 하나. 붙이기와 관리형을 둘 다 둔다** | 두 저장소. claude·codex의 길은 그대로 | 코어 배선, 작성 턴, 진행 루프가 필요하다 | 중간 | **채택** |
| B2. 이름 목록에 `agy`만 더한다 | 가장 작다 | §1.4의 네 가지가 남아 agy run이 멈춘다. 다음 프로바이더에서 같은 일을 또 한다 | 작음 | 기각 |
| B3. 모두 관리형으로 통일한다 | 두 저장소 전체 | 관리형 claude·codex는 Linux 전용이다. 지금 Mac에서 되는 일이 멈춘다 | 큼 | 기각 |
| B4. Desk가 `agy acp`를 직접 띄워 코딩시킨다 | Desk | 코어의 샌드박스와 정지 증명 밖이다. `run.done`을 믿을 수 없고 코딩 실행기가 둘이 된다 | 중간 | 기각 |
| B5. agy가 훅으로 도구 출력을 줄 때까지 기다린다 | 없음 | 언제 될지 모른다. 소유자 결정과 어긋난다 | 없음 | 기각 |

**감수하는 것:** 길이 둘이라 시험도 둘이다. agy는 이어 하기가 없어 끊기면 대화 맥락을 잃는다.

## 3. 능력 계약

서술자에 `coding: CodingWorkerContract`를 둔다. `af_coding_delegation`을 대신한다. 칸마다 답은 둘 중 하나다.

- `Supported { value, evidence }`: 근거는 가짜 CLI 시험 이름이나 실측 이슈다.
- `Unsupported { reason, consequence }`: `consequence`는 사용자가 겪는 일이다.

`Default`, `..` 생략, `Option`, `_ =>`를 쓰지 않는다. 그래서 **프로바이더를 더하면 모든 칸에 답할 때까지 컴파일되지 않는다.**

| 칸 | agy의 답 | 메우는 법 또는 결과 |
|---|---|---|
| `attached` | 미지원 | 훅에 도구 출력이 없다. 관리형만 쓴다 |
| `managed` | 지원 | 전송은 `AcpStdio` |
| `session_identity` | 지원 | `session/new`의 id |
| `command_evidence` | 지원 | ACP의 종료 코드. 없으면 `CommandUnverified`이며 성공이 아니다 |
| `write_confinement` | 지원 | OS 샌드박스만 인정한다. macOS Seatbelt는 실측했다. Linux Landlock ABI 6 이상은 구현만 있고 agy 실측이 없다. 그 밖의 환경은 거절한다 |
| `group_stop` | 지원 | 남은 프로세스 0을 확인해야 정지다 |
| `exit_meaning` | 지원 | 종료 사유와 명령 증거를 함께 본다 |
| `model_observation` | 지원(세션 단위) | 요청과 세션의 모델이 다르면 프롬프트를 보내기 전에 끝낸다. 출처를 `session_config`로 적는다 |
| `authoring` | 실측 전 | §5.2의 작성 턴. 실측 전에는 미지원으로 둔다 |
| `usage` | 토큰만 | USD는 `null`이다. 0으로 보이지 않는다. 예산은 §5.4 |
| `resume` | 미지원 | 끊긴 시도를 닫고 새 세션으로 다시 한다. 대화 맥락은 잃는다 |
| `live_gate` | 필요 | 실측 기록이 없는 호스트는 거절한다(계약 §3.4) |

**약속의 한계.** 서술자만 채워서 되는 것은 전송이 `CliArgs`나 `AcpStdio`일 때다. 새 통신 방식은 어댑터가 하나 더 필요하다. 두 경우 모두 공장 코드는 바뀌지 않는다. 새 모델은 실행 중 조회한 목록과 이름 규칙으로 받으므로 코드 변경이 없다.

## 4. 선택 함수와 사용자가 보는 것

`select_coding_worker(요청, 서술자, 코어 답, 호스트)`는 순수 함수다. 공장, 시작 화면, 워크플로, PM, 위임이 모두 이것만 부른다. 결과는 `{provider, path, model}` 또는 거절 하나다. 위에서부터 첫 거절에서 멈춘다.

| # | 코드 | 조건 | 사용자가 보는 글 |
|---|---|---|---|
| 1 | `provider_not_selected` | 요청과 프로젝트 기본값이 없다 | 코딩 작업자를 골라 주세요. |
| 2 | `unknown_provider` | 등록부에 없다 | 등록되지 않은 프로바이더예요. |
| 3 | `provider_disabled` | 소유자가 껐다 | {이름}이 꺼져 있어요. 설정에서 켤 수 있어요. |
| 4 | `unsupported_af_coding_provider` | 필요한 칸이 미지원이다 | {이름}은 코딩 작업자로 쓸 수 없어요. 없는 기능: {칸의 한국어 이름}. {결과} |
| 5 | `host_backend_missing` | 이 OS에 맞는 샌드박스가 없다 | 이 컴퓨터에서는 {이름}의 쓰기를 안전하게 막을 수 없어요. |
| 6 | `af_too_old` | 코어가 이 기능을 모른다 | {이름}을 쓰려면 `af`를 업데이트해 주세요. |
| 7 | `provider_not_pinned` | 실행 파일이 고정되지 않았거나 해시가 다르다 | {이름} 실행 파일을 다시 등록해 주세요: `af tools resolve` |
| 8 | `host_not_measured` | 이 호스트의 실측 기록이 없다 | 이 컴퓨터에서는 {이름}의 안전 확인이 아직 끝나지 않았어요. |
| 9 | `managed_cost_unobserved` | USD를 못 보는데 허용 횟수가 없거나 다 썼다 | {이름}은 금액을 알려 주지 않아요. 하루 실행 횟수를 정하면 쓸 수 있어요. |

**규칙**

- 함수의 결과가 요청과 다른 프로바이더가 되는 경우는 없다. 자동 대체도, 추천 대체의 자동 실행도 없다.
- 4번은 지금 쓰는 코드와 HTTP 400을 그대로 두고 `missing`만 더한다. 옛 화면과 기존 시험이 이 코드를 읽는다.
- 두 길이 다 되면 붙이기를 고른다. 사용자가 모델을 고르거나 관리형을 요청했을 때만 관리형이다. 그래서 claude·codex의 지금 동작이 바뀌지 않는다. 요청한 길이 안 되면 다른 길로 바꾸지 않고 거절한다.
- 어댑터 폴더 밖에서 프로바이더 이름을 비교하면 `af-arch-lint`가 막는다.

**화면마다 보이는 모습**

| 화면 | 쓸 수 없을 때 |
|---|---|
| Web, Mac 시작 창 | 프로바이더를 숨기지 않는다. 흐리게 두고 바로 아래에 위의 글을 보인다. 시작 단추는 눌리지 않는다. 다른 프로바이더는 사람이 고른다 |
| Web, Mac 공장 화면 | "새 작업을 시작하지 않아요"와 위의 글, 설정으로 가는 단추를 보인다. 항목은 `queued`에 남고 실패 횟수는 늘지 않는다 |
| Android, iOS | 공장 화면과 작업자 선택 화면이 없다. INBOX에 `attach_failed`("연결 실패") 알림 1건을 받는다. 같은 (프로젝트, 프로바이더, 코드)에는 다시 만들지 않고, 풀리면 닫는다. `setup_change`는 이미 "검증 대상이 바뀜"이라는 뜻이라 쓰지 않는다 |
| PM, 워크플로, 위임 | 같은 코드와 글을 돌려준다. 위임이 일반 코딩 세션으로 바뀌는 지금 동작은 유지하고 이유를 보인다 |

클라이언트는 판정하지 않는다. 서버가 스냅숏의 `providers[].codingWorker`에 `{state, path, code, missing, message}`를 싣는다. 옛 앱을 위해 `afCodingDelegation`은 `state == "available"`에서 계산해 계속 보낸다.

## 5. Desk와 코어의 몫

| 주인 | 맡는 것 |
|---|---|
| 코어 | 띄우기, 가두기, 정지, 증거, `run.done`, "지금 이 호스트에서 띄울 수 있는가" |
| Desk | 고르기, 거절 문구, 화면, 진행 루프, 예산 |

### 5.1 맞춰 보기

- 코어에 읽기 전용 `af providers --json`(형식 `af-providers/1`)을 둔다. 프로바이더마다 길, 전송, 플랫폼, 켜짐, 고정, 실측 상태를 낸다. 저장소의 kit가 답한다. 작업자를 띄우는 것도 그 kit이기 때문이다.
- Desk는 서술자와 코어 답이 **둘 다** 된다고 할 때만 고른다. 어긋나면 더 좁은 쪽을 따른다.
- 표지는 `afdesk/7`(agy 관리형, 이미 정한 번호)과 새 `afdesk/10`(이 동사와 작성 턴)이다. `8`은 agy 리뷰어, `9`는 계정별 병렬 리뷰가 쓴다.

| 조합 | 동작 |
|---|---|
| 새 Desk + 옛 `af` | claude·codex 붙이기는 지금처럼 된다. 관리형만 되는 프로바이더는 `af_too_old`다 |
| 옛 Desk + 새 `af` | 새 동사를 부르지 않는다. 지금과 같다 |
| 새 Desk + 새 `af` + 옛 kit | 끝나지 않은 run이 없으면 §25.4대로 kit를 올린다. 있으면 `af_too_old`와 "진행 중인 작업이 끝나면 다시 시도해 주세요"를 보인다 |

**배포 순서:** 말없는 대체 제거 → Desk 능력 계약 → 코어 목록·고정·배선·작성 턴·적합성 시험(상수는 `false`) → Desk 진행 루프와 예산 → 실측 → 코어 상수와 표지 → Desk 개방.

### 5.2 작성 턴

관리형만 되는 프로바이더는 제어기가 턴을 하나 더 띄운다. 같은 프로바이더를 저장소 읽기 전용 샌드박스에서 띄우고 SPEC과 plan JSON만 받는다. 제어기가 기존 검증기로 검사하고 제출한다. 틀리면 `invalid_output`이고 기존 재시도 상한을 쓴다. 모델은 제출 동사를 부르지 않는다. SPEC 승인 규칙은 바꾸지 않는다.

이 출력은 `af`가 형식을 정한 문서다. 응답 글로 다음 도구 실행을 정하지 않으므로 ADR-0028의 경계 안이다.

### 5.3 진행 루프

Desk의 새 호스트 루프가 `waiting.kind == "controller"`인 run의 `waiting.argv`를 단일 호출기로 부른다(계약 §18.2). 공장 루프가 아니다. 공장의 닫힌 동사 다섯 개는 그대로다. `estop`, `boot-hold`, 코어 보류에서는 부르지 않는다.

### 5.4 예산

USD를 지어내지 않는다. 프로젝트 한도 `limits.dailyUnpricedRuns`(기본 `0`)를 둔다.

- `0`: 시작 전에 9번으로 거절한다. 한 번 돌고 공장이 서는 일이 없다.
- `N`: 가격을 원래 주지 않는 프로바이더의 run을 하루 `N`개까지 허용한다. 아는 USD는 계속 일일 예산이 막는다.
- 가격을 줘야 하는 프로바이더의 값이 비었거나 읽기에 실패하면 지금처럼 멈춘다.
- 관리형 codex도 같은 규칙으로 연다. 이름으로 막던 특례는 지운다.

### 5.5 약관 경계

ADR-0028을 그대로 지킨다. 수정하지 않은 공식 `agy acp`만 쓴다. 프록시를 두지 않는다. 로그인 파일, 키체인, 토큰을 읽거나 옮기지 않는다. 막히면 우회하지 않고 거절한다.

## 6. 적합성 시험과 agy 실측

**시험 묶음 하나**를 코어에 둔다. 어댑터마다 가짜 CLI를 만들고 모든 프로바이더가 같은 행을 지난다. 가짜를 고르는 `match`에 새 프로바이더가 없으면 컴파일되지 않는다. CI에서 돌고 유료 호출은 0회다.

| 행 | 통과 조건 |
|---|---|
| 시작 | 세션 id를 기록한다 |
| 안쪽 쓰기 | 커밋이 제어기에 모인다 |
| 바깥 쓰기 | OS가 거절하고 파일이 없다 |
| 정지 | 손자 프로세스까지 0 |
| 크래시 | 시도가 닫히고 같은 시도를 다시 띄우지 않는다 |
| 이어 하기 | 지원이면 같은 세션, 미지원이면 새 세션 |
| 모델 | 요청과 다르면 프롬프트 0회 |
| 사용량 | 모르는 USD는 `null` |
| 거짓 완료 | "끝났다"는 글과 종료 코드 0만으로 `run.done`이 생기지 않는다 |
| 작성 턴 | 잘못된 plan은 제출 0건 |

**agy 실측은 소유자 Mac에서 프롬프트 3회다.** 이미 통과한 M-11·M-12·M-13은 되풀이하지 않는다. 새로 배선한 실제 길만 본다.

| 회 | 증명하는 것 | 증명하지 못하는 것 |
|---|---|---|
| 1 | 작성 턴이 유효한 SPEC과 plan을 낸다 | 성공 비율 |
| 2 | 제어기가 띄운 턴이 안쪽에 쓰고, 바깥 쓰기는 막히고, 모델·사용량·커밋이 남는다. 리뷰 전에 멈춘다 | 리뷰와 `run.done`(가짜 CLI 시험이 맡는다) |
| 3 | 실행 중 `af abort` 뒤 남은 프로세스가 0이다 | 다른 agy 버전 |

실패도 1회로 센다. 자동 재시도와 CI 호출은 없다. 시작 전에 소유자가 이슈에 승인을 적는다. 다른 호스트는 M-11·M-12·M-13의 9회와 위 3회, 모두 12회이고 승인이 따로 필요하다.

## 7. `#2564`와 맞물리는 곳

되돌리기 설계(`27413c61b`의 `design/SPEC/notes/post-deploy-rollback.md`)와 비교했다. **서로 막는 모순은 없다.** 맞춰야 할 곳은 여섯이다.

| # | 겹치는 곳 | 문제 | 맞추는 법 |
|---|---|---|---|
| 1 | 되돌리기 시험은 기본 프로바이더만 바꿔 상태와 INBOX가 같은지 본다 | 이 설계에서는 agy가 기본이면 새 작업이 거절되고 INBOX에 `attach_failed`가 생긴다. `queued`에서 시작하는 시험은 달라진다 | `#2568`·`#2569`의 시험은 **이미 병합된 항목**에서 시작한다 |
| 2 | 공장 상태 | `paused(regression)`와 `workerRefusal`이 함께 있을 수 있다 | 정지가 먼저다. 정지 중에는 선택 함수를 부르지 않는다. 화면은 정지 이유를 위에 둔다. 재개하면 다시 판정한다 |
| 3 | 연속 실패 횟수 | 거절을 실패로 세면 공장이 `failures`로 서서 회귀 정지를 가린다 | 거절은 세지 않는다 |
| 4 | 일일 한도 | 되돌리기는 모델 비용이 0이라 예산이 막지 않는다 | `dailyUnpricedRuns`는 `af start`만 센다. 되돌리기 PR은 세지 않는다 |
| 5 | 설정 저장 | 두 설계 모두 공장 `limits`에 값을 더한다. 지금은 저장되지 않는다(`#2562`) | W8과 `#2568` 모두 `#2562` 뒤에 한다 |
| 6 | 같은 파일 | `loop_task.rs`, `af_port.rs`, 계약 §7.7, ADR-0013 부록 A를 둘 다 고친다 | 동시에 열지 않는다. N1을 `#2565`보다 먼저 병합하기를 권한다 |

알림 종류는 겹치지 않는다. 되돌리기는 `pr_review`와 정지 알림을 쓰고, 이 설계는 `attach_failed`만 쓴다.

## 8. 스스로 깨 보기

| # | 반례 | 답 | 지키는 시험(제안) |
|---|---|---|---|
| 1 | agy가 기본인 공장이 지금 돈다 | N1이 대체를 없앤다. 항목은 `queued`에 남는다 | `factory_unsupported_provider_starts_nothing` |
| 2 | 내일 프로바이더가 추가된다 | 서술자와 가짜 CLI가 없으면 컴파일되지 않는다 | `rustc` `E0063`, `E0004` |
| 3 | 새 프로바이더가 능력을 거짓으로 적는다 | 적합성 행이 실제로 띄워 본다. 코어 답과도 맞춰 본다 | `conformance_*` |
| 4 | 훅이 없는 프로바이더 | 붙이기를 고르지 않는다. 샌드박스가 없으면 5번으로 거절한다 | `select_without_hooks_requires_managed` |
| 5 | 새 Desk와 옛 `af` | 관리형은 `af_too_old`. 붙이기는 그대로다 | `select_old_af_keeps_attached_only` |
| 6 | 고른 뒤 띄우기 전에 `af`나 agy가 바뀐다 | 코어가 띄우기 직전에 고정 해시와 켜짐을 다시 본다. Desk의 판정은 허가가 아니다 | `launch_rechecks_pin` |
| 7 | 시작 요청 뒤 프로젝트 기본값이 바뀐다 | 고른 프로바이더를 시작 전에 항목에 적는다. 같은 `request_id`는 같은 값을 쓴다 | `factory_retry_keeps_selected_provider` |
| 8 | 작업자가 `run.done`을 흉내 낸 파일을 쓴다 | 원장은 샌드박스 밖이다. 완료는 제어기가 정한다 | `conformance_forged_completion` |
| 9 | agy가 종료 코드 0으로 끝났지만 명령은 실패했다 | 명령 증거가 없거나 실패면 성공이 아니다 | `conformance_exit_zero_command_failed` |
| 10 | agy가 다른 모델로 응답한다 | 세션 모델이 다르면 프롬프트를 보내지 않는다. 턴 도중의 교체는 볼 수 없어 `session_config`로만 표시한다 | `conformance_model_mismatch_sends_nothing` |
| 11 | 작업자가 배경 프로세스를 남기고 끝난다 | 남은 프로세스 0을 확인해야 결과를 모은다 | `conformance_stop_reaps_descendants` |
| 12 | 진행 루프가 띄운 직후 Desk가 꺼진다 | 코어는 배정한 시도를 다시 띄우지 않는다. 다시 켜진 루프는 board를 읽고 이어 간다 | `progress_loop_restart_no_second_worker` |
| 13 | 두 Desk 창이 같은 run을 진행시킨다 | 코어의 run lock 안에서 하나만 이긴다 | `progress_loop_concurrent_single_launch` |
| 14 | 작성 턴이 쓰기 범위를 저장소 전체로 적는다 | 기존 plan 검증기와 보호 경로가 거절한다. 검증기가 못 잡는 넓은 범위는 리뷰와 PR 크기 한도에 기댄다 | `authoring_protected_scope_refused` |
| 15 | 가격 없는 run이 동시에 둘 시작해 한도를 넘는다 | 시작을 기록하는 트랜잭션 안에서 센다 | `unpriced_runs_cap_is_atomic` |
| 16 | agy가 자동 업데이트된다 | 해시가 달라 `provider_not_pinned`다. 다시 실측할지는 §10의 2번이다 | `launch_rechecks_pin` |
| 17 | 능력이 풀렸다 막혔다 해서 알림이 쌓인다 | 키가 같으면 한 건을 고쳐 쓴다 | `worker_refusal_inbox_deduped` |

## 9. 슬라이스

이슈 하나가 PR 하나다. 바로 쓸 이슈 본문은 이 ADR의 PR 설명에 있다. 크기는 추정이다(S 300줄, M 800줄, L 1,500줄 이하).

| # | 저장소 · 패키지 | 내용 | 선행 | 크기 |
|---|---|---|---|---|
| N1 | Desk · `af-desk-server` | 공장의 말없는 claude 대체 제거, `workerRefusal` | 없음 | S |
| N2 | Desk · `desk-gpui` | Mac 시작 창의 말없는 대체 제거 | 없음 | S |
| W1 | Desk · `af-desk-server` | 능력 계약, 선택 함수, 스냅숏 필드, 이름 비교 금지 규칙 | N1 | L |
| W2 | 코어 | `af providers --json`, 이름 비교를 서술자로 | 없음 | M |
| W3 | 코어 | agy 실행 파일 고정 | W2 | S |
| W4 | 코어 | 관리형 ACP를 run 배정에 배선. 상수는 `false` | W3 | L |
| W5 | 코어 | 작성 턴 | W4 | M |
| W6 | 코어 | 적합성 시험 묶음 | W5 | M |
| W7 | Desk · `af-desk-server` | `af run-tasks` 진행 루프 | W1, W2 | M |
| W8 | Desk · `af-desk-server` | `dailyUnpricedRuns` | W1, `#2562` | S |
| W9 | Desk · Web | 서버 답으로 고르고 이유를 보이기 | W1, W8 | M |
| W10 | Desk · `desk-gpui` | 같은 것 | W1, N2 | S |
| W11 | 소유자 | agy 실측 3회 | W6, W7 | 기록 |
| W12 | 코어 | 상수 켜기, `afdesk/7`·`afdesk/10` | W11 | S |
| W13 | Desk · `af-desk-server`, 계약 | 확정 문구 K1–K5·K10·K15 반영과 agy 개방 | W8–W10, W12 | S |

- N1, N2, W2는 지금 시작할 수 있다.
- W3·W4·W12는 agy 노트의 A-W1·A-W2·A-W3을, W13은 D-C0b·D-C1을 대신한다.
- 모바일 이슈는 없다. 기존 INBOX가 이 알림을 바르게 보이는지는 N1의 수락 조건이다.

### Class A/B와 Unship

| 부류 | 대상 | 지우는 조건 |
|---|---|---|
| A | 능력 계약, 선택 함수, 대체 금지, 샌드박스, 정지 증명, 띄우기 직전 재확인 | 없음 |
| B | `dailyUnpricedRuns` | 등록된 프로바이더가 모두 USD를 주면 지운다 |
| B | 작성 턴 | 등록된 프로바이더가 모두 붙이기를 지원하면 지운다 |
| B | 진행 루프 | 코어가 제어기 단계를 스스로 이어 가면 지운다 |

`AFDESK_B_OFF=1`이면 관리형 길을 고르지 않는다. 붙이기는 그대로 된다.

## 10. 소유자가 정할 것

| # | 질문 | 권고 |
|---|---|---|
| 1 | 금액을 모르는 run의 하루 허용 횟수 기본값은? | `0`. agy로 공장을 돌릴 프로젝트만 숫자를 넣는다 |
| 2 | agy 버전이 바뀌면 다시 실측할까? | 초기화 응답의 능력이 같으면 §6의 2회차 1회, 다르면 12회 |
| 3 | 실측한 Mac 말고 다른 호스트도 열까? | 필요할 때 호스트마다 승인한다. 그전에는 `host_not_measured`다 |

## 11. 미확인

- `[미확인]` agy가 유효한 SPEC과 plan을 내는 비율. 1회 실측은 가능하다는 것만 보인다.
- `[미확인]` Linux Landlock에서의 agy 동작.
- `[미확인]` 코어 CI의 Linux 러너가 Landlock ABI 6을 주는지. macOS 러너는 Seatbelt 시험을 이미 돌린다(`agentflow-core:.github/workflows/ci.yml:157`).
- `[미확인]` 붙이기 codex가 USD를 남기는지. 이 설계는 그 동작을 바꾸지 않는다.
- 코어 설계 문서에 `#2070`의 3/3 결과가 아직 없다. 계약 §3.4가 요구하므로 W4 전에 기록해야 한다.
