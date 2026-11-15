# 설계 메모: 재부팅·PID namespace 변경 뒤 미수거 generation의 정지 (2026-11-15, 코드보다 먼저)

- 상태: **결정됨 (2026-11-15, 사용자)**.
  1. **F5′ + F3을 구현한다.** RED 시험 먼저, af-cli(`collect_branch`의 boot 변경 분기, 단일 수거, F3 반환 계약·`has_collectible`)와
     af-install `status` 문구만 바꾼다. af-core·원장 형식은 바꾸지 않는다.
  2. **F2′ + F7은 다음 항목**으로 따로 설계·구현한다(원장 형식이 바뀌므로 그때 다시 결정).
  3. **F6은 보류**한다(후보로만 남긴다).
- 출처: `managed-stop-order.md` 8절(별도 항목으로 열기로 한 사용자 결정, 2026-11-15).
- 재현 자료: 작업 세션 컨테이너의 scratch(커밋하지 않음, 원장 내용 포함 가능). 절차는 3절에 있어 다시 만들 수 있다.

## 1. 문제

managed worker의 quiescent stop receipt가 기록됐지만 아직 수거되지 않은 generation이 있다. 그 뒤 boot epoch가 다르게
관측되거나(재부팅) 명령이 다른 PID namespace에서 실행되면, 그 generation은 수거되지 않는다. 그런데 `status`는 "continue로
진행 가능"을 보일 수 있다.

### 1.1 수거기 쪽

수거기는 `managed.started`에 기록된 boot epoch(`af_sandbox::epoch`, Linux에서는 `/proc/sys/kernel/random/boot_id`)와 PID
namespace(`/proc/self/ns/pid`의 dev/ino)를 지금 값과 비교한다. 다르면 아무것도 기록하지 않고 `Err(unknown())`를 낸다.

- **단일**(`collect`, `crates/af-cli/src/managed.rs`)
  - stop receipt의 quiescent·exit 0·signal 없음 등을 epoch 검사보다 먼저 본다. 그것들이 아니면 epoch 검사 전에 Unknown이다
    (recovery에서도 `!stopped`라 이미 AbortOnly다).
  - worker `provider.error` 검사는 epoch 검사 **뒤**다. 그래서 exit 0 stop은 오류가 있든 없든 epoch 검사까지 간다.
  - 오류가 있으면 recovery는 `invalidated`로 이미 AbortOnly다(이름 있는 정지). 정지가 되는 것은 **exit 0·오류 없음**인 경우다.
- **fan-out**(`collect_branch`): epoch·namespace 검사가 signal·timeout → 공급자 보고 오류 → 0 아닌 종료(crash) → handoff 판정보다
  **먼저**다. 그래서 stop은 됐지만 수거되지 않은 가지는 결과와 무관하게 모두 멈춘다.

### 1.2 recovery·명령 쪽

af-core recovery는 순수 함수라 boot epoch·namespace를 보지 않는다. fan-out의 위 상태와 단일 경로의 exit 0·오류 없음 상태를
`blocked(unknown_unresolved)` + `ResumeClosed[continue]`로 분류한다. 단일 경로의 `decide`는 `managed.allocated`가 있고
`managed.applied`가 없으면 `task.*` 레코드를 읽기 전에 이미 `unknown_unresolved`를 고른다.

그러나 `continue`는 그 generation을 움직이지 못한다.

- fan-out: `continue`가 수거 오류를 삼킨다(`let _ = collect_branch`). `run-tasks --collect`도 마지막이 아닌 가지에서는 삼킨다.
  수거기의 닫힘 기록이 더해지지 않는다(`observe_for_managed` 같은 관측 기록은 더해질 수 있다).
- 단일: `collect_for_continue`가 오류를 올려 `continue`가 매번 exit 2로 실패한다. stderr는 "stop/result authority is
  unproven … status or abort"인데, `status`는 `[continue]`를 보인다.

### 1.3 결과

INV-9의 "이름 없는 정지"다. `ResumeClosed`인데 Σ′의 어떤 사건도 Decision을 바꾸지 못한다. `abort`는 동작한다(출구는 있으나
표시되지 않는다).

## 2. 범위와 가능성

- **조건**: quiescent stop receipt가 영속된 뒤 수거가 끝나기 전에 boot epoch 관측값이나 namespace가 바뀌어야 한다. 수거 전에
  멈추는 길은 여럿이다.
  - supervisor가 죽는다: 전원 손실, host 재부팅, SIGKILL.
  - 수거 직전의 `observe_for_managed`가 실패한다.
  - 수거가 일시 오류로 실패한다.
  - A′(`managed-stop-order.md`) 뒤에는 stop receipt가 마지막 종료 기록이다.
- **안전 근거는 영속된 quiescent receipt다.** 그 generation의 프로세스 그룹이 정지했다는 증명은 원래 supervisor가 쓴 stop
  receipt에 있다. epoch는 증명이 아니다. bind mount로 다른 UUID를 보이게 할 수 있다(재현이 그렇게 했다; `epoch.rs` 문서도 "변경은
  불확실성"이라고 쓴다). "boot가 바뀌었으니 원래 supervisor·worker는 없다"는 환경 조건(정상 host에서 boot_id가 바뀌었다면 재부팅이
  있었다)이지 보장이 아니다. 그래서 닫는 동작의 정당성은 receipt에서 오고, epoch는 "이 프로세스가 결과를 읽을 권한이 없다"는 판단의
  근거일 뿐이다.
- **boot 변경과 namespace 변경은 같지 않다.**
  - boot 변경: 같은 host 환경이라면 원래 supervisor와 worker는 없을 것이다. 결과를 읽을 권한은 어느 쪽이든 없다(epoch 규칙).
  - namespace만 다름: 원래 namespace에서는 정상 수거가 가능할 수 있다. 원래 supervisor가 아직 살아 수거 중이거나, 원래
    namespace의 사용자가 아직 `continue`하지 않은 경우다. 다른 namespace에서 실행한 명령이 그 결과를 버리면 안 된다.
  - 같은 boot의 **영구** namespace 변경: 컨테이너는 host 커널의 `boot_id`를 공유한다. 컨테이너 재시작, 다시 만든 CI runner,
    sandbox 재실행은 namespace만 바꾸고 원래 namespace는 없어진다. 이때 "원래 namespace로 돌아가 수거"는 할 수 있는 조치가 아니다.
    host 재부팅보다 흔할 수 있다.
- **같지 않은 경우**: worker가 **실행 중**일 때의 재부팅은 stop receipt가 없으므로 stop 미증명 → Unknown → AbortOnly로 바르게
  분류된다(재현에서 확인). 정지는 stop 됨·미수거 generation에서만 생긴다.

## 3. 재현 (제품 변경 없이)

wrapper로 재부팅과 namespace 변경을 흉내 낸다. root에서 확인했고, 비특권(uid 65534)에서도 `unshare -Urm` + bind mount,
`unshare -Urpf --mount-proc`가 동작함을 확인했다(af 자체를 그 uid mapping 아래서 돌리는 것은 미확인).

- boot 변경: `unshare -m` + 가짜 파일을 `/proc/sys/kernel/random/boot_id` 위에 bind mount.
- namespace 변경: `unshare --pid --fork --mount-proc`.
- 절차: 깨끗한 exit-0 worker를 `AF_TEST_KILL_AFTER=managed.stopped`로 돌려 미수거 generation을 만든 뒤, wrapper 안에서
  `status`·`continue`·`run-tasks --collect`·`abort`를 부른다.

결과(boot·namespace 두 경우 같음):

| | 단일 경로 | fan-out (t1 정지, t2 정상) |
|---|---|---|
| `status` | `blocked(unknown_unresolved)`, `ResumeClosed[continue]` | 첫 `continue` 전 t2 `advance`, 뒤로 `blocked(unknown_unresolved)`, `ResumeClosed[continue]` |
| `continue` | 매번 exit 2, stdout 빈칸, stderr "unknown_unresolved … abort" | t2만 진행하고 exit 2, 수거 오류는 보이지 않음, 반복해도 t1 닫힘 기록 없음 |
| `run-tasks --collect` | exit 2 | `--task t1` exit 2 |
| t1 원장 | 처음 `run.blocked` 하나 말고 기록 없음 | `managed.stopped`에서 영원히 멈춤 |
| `abort` | 동작(exit 0), `attempt.cancelled`·`run.aborted` | 동작(exit 0), `run.aborted` |
| 대조(변경 없음) | 정상 수거·`managed.applied` | 정상 수거·`task.published` |

## 4. 대안

공통 원칙(모든 대안):

- 닫는 기록은 quiescent stop receipt가 영속된 generation에만 쓴다. stop이 없거나 비quiescent이면 기록하지 않는다(지금처럼
  Unknown, recovery에서 AbortOnly). quiescent여도 interrupted·escaped·output_truncated·spawn_errno가 표시된 stop은 지금처럼
  기록 없이 Unknown이다(수거기가 그 앞에서 거부한다). 그런 stop은 `quiescent: true`라 fan-out recovery가 미증명으로 보지 않으므로
  host 변경 없이도 같은 종류의 정지일 수 있다 — 이 메모 범위 밖, 따로 확인할 항목이다(8절).
- 관측 실패는 그 관측이 필요한 판정에서만 닫기를 막는다. boot 변경 판정(F5′의 4)은 `epoch::current()` 관측이 성공하고 형식이 맞는
  UUID여야 한다. namespace 비교가 필요한 경로(boot가 같을 때의 namespace 검사)는 `namespace()` 관측이 성공해야 한다(`--mount-proc`
  없는 `unshare --pid` 같은 오류면 기록하지 않는다). 원장만으로 정해지는 판정(F6의 1)은 어떤 관측도 필요 없다.
- 원장에 이미 있는 사실로 정해지는 판정은 epoch·namespace와 무관하게 같은 결과를 내야 한다. 디스크의 handoff를 읽어야 하는
  판정만 권한(epoch·namespace)에 묶인다.

### F5′. boot 변경이면 기존 판정 순서대로 원장만으로 닫는다

boot epoch 관측이 성공했고 `managed.started`의 값과 다르면, 수거기가 run lock 아래에서 원장 append로 그 attempt를 닫는다. 이때
namespace 관측은 요구하지 않는다(boot가 바뀌면 namespace 비교는 의미가 없다; 관측 실패가 닫기를 막지 않는다). 디스크의
generation은 읽지 않는다. 판정 순서는 지금 `collect_branch`의 순서를 그대로 지킨다(parallel-fanout §10.5).

1. signal·timeout(supervisor가 직접 보낸 정지) → `task.failed{timeout|signal}`(지금과 같다; 둘 다 있으면 timeout이 이긴다,
   `stop_cause`).
2. 공급자 보고 worker 오류(`provider_reported`; `api_retry`·`exit_code` 관측은 빼는 지금 규칙 그대로): 소비 범주가 하나라도 있으면
   **첫 소비 범주**로 `task.failed{category}`, 비소비 범주만 있으면 `task.unknown{provider_error}`(abort-only, 재시도 없음).
3. 0 아닌 종료 → `task.failed{crash}`. `api_retry`·`exit_code` 관측만 있고 종료가 비정상이면 여기다.
4. 그 밖(깨끗한 exit 0·공급자 보고 오류 없음 — handoff를 읽어야 판정되는 경우) → `task.failed{cause: unknown}`. `api_retry`·
   `exit_code` 관측만 있는 깨끗한 exit 0도 여기다. `FailedCause::Unknown`은 정본 §5
   목록에 있으나 뜻이 정해져 있지 않으므로, "stop 증명됨, 결과를 읽을 권한 없음(boot 변경)"으로 처음 정의한다.

1–3은 A′ 뒤 원장에 모두 있으므로(오류가 stop receipt보다 먼저 영속된다) boot 변경과 무관하게 같은 결과다. 이로써 F5′는 boot
변경의 경우 parallel-fanout §10.5의 판정 순서("정지 증명(quiescent·boot epoch·namespace) → signal …")에서 boot epoch 검사를 원장
판정 뒤로 옮긴다. §10.5의 그 문장을 고친다(7절 6). 예: quiescent +
signal 9 + `provider.error{overloaded}`는 지금도 F5′에서도 `task.failed{signal}`이다(`test_fanout_provider_error.py`가 고정한 계약).

단일 경로는 1.1대로 epoch 검사까지 오는 것이 exit 0 stop뿐이다. 오류가 있으면 지금처럼 기록 없이 Unknown이다(recovery에서 이미
AbortOnly). 오류가 없으면 4로 닫는다.

- **af-core 변경 없음, schema 변경 없음.**
  - 단일: `task.failed`면 recovery의 `invalidated`로 AbortOnly `[abort]`다. 수거기의 `check_current`가 `TaskFailed`를 닫힘으로
    보므로 멱등이다.
  - fan-out: `task.failed`는 소비 실패라 `max_attempts` 안에서 새 attempt가 예약된다. 다 썼으면 `blocked(attempt_cap)`이다.
    stop은 증명됐으므로 INV-4에 걸리지 않는다. `task.unknown{provider_error}`는 지금과 같은 닫힌 가지(abort-only)다. 수거기의
    `resolved()`가 닫힘을 보므로 멱등이다.
- **설계와 맞는다**: 정본 §14.1 장애 표의 host 재부팅 행은 "unknown 처리 후 재배정"이다. 4의 fan-out 동작이 그것이다.
- **비용**: 4는 유효했을 수 있는 결과를 "실패"로 기록하고, fan-out은 attempt 하나를 소비한다. 같은 boot에서 boot_id를 bind mount로
  바꿔 보이게 한 환경이면, 원래 namespace가 아직 수거할 수 있었던 결과를 사용자 의도 없이 버린다(F7의 오용 위험과 같은 종류이나
  사용자 동작이 없다).
- **INV-9**: fan-out은 재배정이나 attempt_cap으로 Decision이 바뀐다. 단일 경로는 Decision이 `unknown_unresolved` 그대로이고
  class만 ResumeClosed → AbortOnly다(하니스의 기존 완화 `inv9_resume_to_abort_by_collection`과 같은 종류).
- **해결 범위**: boot 변경 두 경우(단일·fan-out)만 푼다. namespace만 다른 경우, 특히 같은 boot의 영구 namespace 변경은 풀지
  않는다(INV-9 위반이 남는다). 이것은 **부분 해결**이다. 나머지는 F7·F2′다.

### F6. epoch·namespace 검사를 원장 판정 뒤로 옮긴다 (F5′의 일반화)

fan-out `collect_branch`의 순서를 다음처럼 나눈다.

1. 원장만으로 정해지는 판정(F5′의 1–3)을 epoch·namespace와 무관하게 먼저 한다.
2. 그다음 boot epoch 검사: 다르면 F5′의 4.
3. 그다음 namespace 검사: 다르면 기록하지 않는다(F3 보고, 또는 F7·F2′).
4. 그다음 handoff 판정(지금과 같다).

이렇게 하면 namespace만 다를 때도 1–3에 해당하는 가지는 닫힌다. namespace 변경으로 남는 정지는 exit 0·오류 없음 가지로 줄어든다.
F5′와 다른 점은 둘이다. (1) namespace 검사의 위치. (2) F6에서는 원장 판정이 epoch **관측**보다 먼저이므로, epoch 관측이 실패해도
원장 판정(1)으로 닫을 수 있다(F5′는 boot 변경을 관측해야 닫는다). 이것이 별도 결정이다. 단일 경로는 epoch
검사 앞에 이미 원장 판정이 있으므로 해당이 적다.

### F7. 사용자가 부르는 명시적 폐기 동사 (namespace 변경용)

`continue`(또는 `run-tasks --collect`)에 명시적 폐기 옵션을 둔다(예: `--discard-stopped <task>`). 영속된 quiescent stop receipt가
있고 미수거인 generation에만 동작한다.

- 결과는 읽지 않고 버린다. 원장에는 사용자 권한과 함께 닫힘을 쓴다. 지금 `task.failed`·`task.unknown` payload는
  `authorized_by`를 허용하지 않는다(`record.rs`, `deny_unknown_fields`). 두 길이 있다.
  - 권한 레코드와 조합: 사용자 권한을 담는 기존 형식의 레코드(`attempt.cancelled`처럼 `authorized_by`를 가진 것, 또는 새 권한
    레코드)를 먼저 쓰고, 이어 기존 형식의 닫힘(`task.failed{unknown}` 등)을 쓴다.
  - payload 확장: `task.failed`/`task.unknown`에 선택 필드 `authorized_by`를 더한다. schema 확장이므로 옛 kit는 그 원장을 읽지
    못한다(6절).
- attempt 소비는 F5′의 4와 같게 할지(fan-out 재배정) 정해야 한다.
- 불변식: Σ′에 새 사용자 동작이 들어간다. INV-9가 성립하려면 그 동작이 `status`에 출구로 보이고, 동작 뒤의 전이가 정의돼야 한다.
  F7의 조건(영속된 quiescent stop, 미수거)은 원장만으로 판정되므로, recovery를 확장해 그런 generation이 있으면 폐기 출구를 보이게
  할 수 있다(F2′ 없이). 다만 그렇게 하면 정상 run의 "stop 직후·수거 전" 짧은 창에도 폐기 출구가 보인다. 수거 거부가 실제로
  일어났을 때만 보이게 하려면 F2′가 필요하다.
- 원래 namespace가 살아 있을 때 잘못 부르면 유효한 결과를 버린다. 사용자 명시 동작이므로 받아들일 수 있는 위험이다.

### F2′. 수거 거부를 원장에 영속 분류하고 recovery가 읽는다

수거기가 epoch·namespace 불일치로 거부할 때, 그 사실을 관측 레코드로 남긴다(예: `managed.collect_refused{reason:
boot_changed | namespace_changed}`). 원래 namespace에서 나중에 수거되면 그 기록은 해소된다(수거 기록이 뒤에 있으면 무효). F2′의
고유한 가치는 **거부 사유를 영속 표시**하는 것이다: `status`가 원장만으로 "namespace가 달라 거부됨"을 말하고, F7의 출구를 실제
거부가 있었을 때만 보이게 한다.

- recovery가 이 기록을 읽어, 거부된 미수거 generation을 `ResumeClosed[continue]`가 아니라 출구가 정확한 class로 보인다. 예:
  `namespace_changed`면 `[env(원래 namespace에서 수거), discard(F7), abort]`.
- 장점: `status`가 원장만으로 맞는 말을 한다(INV-9 성립). F7의 출구 근거가 된다.
- 비용: 새 레코드 종류(schema 확장), af-core recovery 변경, 하니스 모형 변경.

### F1. 새 reason `task.unknown{host_changed}` (F5′의 4 대신 비소비·abort-only)

- `UnknownReason`에 새 값을 더한다. 옛 kit는 새 원장을 `ledger_corrupt`(abort-only)로 읽어 닫힌 쪽으로 실패한다(`provider_error`
  때 받아들인 거래).
- 기존 값 `liveness_unavailable` 재사용은 하지 않는다. 정본 §4.2의 뜻("owner 생존을 확인할 수단이 없다 — worker가 살아 있을 수
  있다")과 다르고, 옛 kit가 그 기록을 읽고도 `[continue]`를 보여 열린 쪽으로 실패한다.
- af-core 변경:
  - fan-out `instance_work`와 `provider_closed()`가 닫힌 Unknown 가지를 `{provider_error, host_changed}` 명시 집합으로 본다
    (`TaskUnknown(_)` 전체가 아니다; `cancelled`는 따로다). category는 `host_changed`에서 없음이다.
  - 단일 recovery의 `invalidated`에 더하고, 수거기 `check_current`·`has_collectible`이 `TaskUnknown`을 닫힘으로 보게 한다(지금은
    `TaskFailed`만 보므로, 그대로면 `continue`마다 기록이 쌓인다).
- 같이 바꿀 읽기: 가지 닫힘 문구(`project.rs`, `live.rs`, af-install `status.rs`), af-install 단일 경로 문구, 하니스
  `p2_check`·`p2_category_check`.
- 정본 §14.1의 "재배정"과 다르다.

### F3. 표시와 반환 계약 (F5′·F6·F7에 붙인다)

- **반환 계약**: 닫힘 기록의 append가 성공한 경우와 미해결 오류를 구별한다. 지금 `branch_failed`는 `task.failed` append가
  성공해도 `Err`를 돌려준다. 이것을 그대로 `?`로 올리면 같은 `continue`의 다른 가지 수거와 재예약이 막힌다. 닫힘은 "해결된 결과"로
  돌려주고, 거부(권한 없음)·I/O 실패만 오류로 돌려준다.
- **fan-out**: `continue`와 `run-tasks --collect`는 수거 거부를 삼키지 않고 보고에 싣는다.
- **단일**: 닫힌 뒤 `continue`가 다시 수거를 시도하지 않게, `has_collectible`이 그 attempt의 `TaskFailed`를 닫힘으로 본다(CLI 변경;
  `invalid_output` 닫힘 뒤의 `continue`도 같이 바뀐다). 그러면 `continue`는 run의 Decision(`blocked(unknown_unresolved)`)을
  보고한다. 이 보고에는 class·exits가 없으므로 AbortOnly라는 말은 `status`가 한다.
- **안내 문구 (boot 변경)**: 닫힌 뒤 단일 경로에서 `managed_unknown_unproven`은 `invalidated` 때문에 여전히 참이다. 그대로면
  af-install `status.rs`의 recovery 문구가 증명된 stop에 대해 "stop authority is unproven"이라고 말한다. `status.rs`에
  `task.failed{cause: unknown}`(boot 변경으로 결과를 읽지 않고 닫음)을 알아보는 갈래를 더해 그 문구를 바꾼다. 이것은 af-install의
  표시 변경이고 af-core는 바뀌지 않는다.
- **안내 문구 (namespace만 다름)**: `status`는 원장만 읽으므로(af-core recovery를 거친다) namespace 변경을 알 수 없다. epoch·namespace를
  관측하는 것은 managed.rs의 수거기뿐이다. 그래서 F2′ 없이는 이 안내를 `continue`·`run-tasks --collect`의 출력에만 낼 수 있다:
  "원래 PID namespace에서 수거하거나 abort"(F7이 있으면 그 동사도). 출구 어휘로는 기존 `Exit::Env`가 맞다. `status`에 보이려면
  F2′가 필요하다.
- 이것만으로는 INV-9 위반(1.3)이 남는다. 단독으로는 부족하다.

### F4. 재부팅 뒤에도 수거를 허용한다

**기각한다.** "OS 재시작 뒤의 재사용·수거를 허용하지 않는다"는 의도된 규칙(`af_sandbox::epoch` 문서)을 뒤집는다. 원장으로는
receipt가 재부팅 전에 쓰였음이 보인다(`managed.stopped`의 writer는 `managed.started.boot_epoch`를 쓴 같은 supervisor뿐이다).
하지만 결과 출력의 신뢰는 epoch 규칙이 정한다.

## 5. 권고

1. **F5′ + F3**을 구현한다. boot 변경 두 경우(단일·fan-out)를 af-core·schema 변경 없이 푼다. 기존 판정 순서를 지키고, 정본 §14.1의
   "재배정"과 맞다. **부분 해결**이다.
2. 같은 boot의 영구 namespace 변경까지 INV-9를 지키려면 F7(폐기 동사)과, 그 출구를 `status`에 보이고 폐기 뒤 전이를 정의하는
   recovery 확장이 필요하다. 출구를 실제 거부가 있었을 때만 보이려면 F2′도 더한다. 권고: **F2′ + F7**을 F5′ 다음 항목으로 연다.
3. F6은 namespace 변경 때 정지하는 가지를 exit 0·오류 없음으로 줄인다. 판정 순서 위치를 바꾸므로 별도 결정이다.

## 6. 원장 형식·재생 호환성

- **고정 원장의 재생**: 같은 바이트의 옛 원장을 재생하면 Decision 열과 `decisions_digest`는 바뀌지 않는다. F5′·F6은 af-core를
  바꾸지 않는다. F1·F2′는 af-core를 바꾸지만 옛 원장에는 새 레코드가 없으므로 Decision은 같다.
- **구 generation의 새 수거 동작**: 업그레이드 전에 stop 됐고 미수거인 구 generation을 새 binary가 수거하면, F5′는 그 원장에
  닫힘 레코드를 **더한다**. 그 원장의 `decisions_digest`는 rows를 포함하므로 더하기 전과 다르다(같은 원장이 아니다). 이것은 의도된
  새 동작이다. 업그레이드 운영 규칙(`managed-stop-order.md` 4절: 업그레이드 전에 진행 중인 run을 끝낸다, 같은 VERSION의 다른
  빌드를 설치하지 않는다)을 따르면 이 경우는 생기지 않는다.
- **F1**: 닫힌 enum 확장이다. 옛 kit는 새 원장을 `ledger_corrupt`로 읽는다(닫힌 쪽 실패).
- **F2′**: 새 레코드 종류다. 옛 kit는 새 원장을 읽지 못한다(같은 거래).
- **F7**: 권한 레코드와 조합하면 기존 형식만 쓰므로 옛 kit도 읽는다(권한 레코드가 새 종류이면 그만큼 확장). payload에
  `authorized_by`를 더하면 schema 확장이라 옛 kit는 읽지 못한다.

## 7. 검증 계획

1. **사전등록**: 하니스에 "host 변경" 환경 사건을 넣기 전에 예측을 적는다.
   - 변경 전: stop·미수거 상태에서 INV-9 위반(`ResumeClosed`인데 아무것도 움직이지 않음).
   - F5′ 뒤: boot 변경에서 fan-out은 재배정(또는 attempt_cap)으로 통과, 단일은 기존 완화 범주.
   - namespace 변경은 F5′ 뒤에도 위반이 남음(부분 해결의 확인). F2′+F7이면 통과.
   - 하니스는 fan-out만 모형화한다. 단일 경로는 e2e와 af-core 단위 시험으로 본다.
2. **하니스**: stop·미수거 generation에 "boot 변경"·"namespace 변경" 사건을 열고, 수거기 모형이 F5′(필요하면 F6·F7·F2′)대로
   동작하게 한다. 변이: 닫지 않는 모형(지금 동작)에서 INV-9로 실패해야 한다.
3. **e2e** — fixture 방식(`managed.started.boot_epoch`가 다른 값인 원장을 손으로 만든다; 두 수거기 모두 디스크를 읽기 전에
   원장만으로 epoch 검사까지 간다; `Context::open`이 요구하는 것을 먼저 확인)을 우선하고, `unshare` wrapper는 보조다. 지원하지 않는
   환경에서는 skip하고 사유를 크게 남긴다. 구현 전 RED를 먼저 확인한다. 경우:
   - 오류 조합: 소비만, 비소비만, 소비+비소비 혼합(첫 소비 범주로 `task.failed`).
   - signal·timeout과 오류가 함께 있는 stop(signal·timeout이 이긴다), signal과 timeout이 함께(timeout이 이긴다).
   - fan-out: `api_retry`·`exit_code` 관측만 있는 stop — 깨끗한 exit 0이면 4, 비정상 종료면 crash. 단일 경로는 worker
     `provider.error`가 하나라도 있으면 지금처럼 기록 없이 Unknown이다(공급자 보고 여부와 무관).
   - exit ≠ 0·오류 없음(crash).
   - `max_attempts` 여유가 있을 때(새 attempt 예약)와 다 썼을 때(`attempt_cap`). "항상 attempt 2"를 단언하지 않는다.
   - boot 관측 실패, 형식이 틀린 boot_id: F5′에서는 수거기의 닫힘 기록 없음(F6이면 원장 판정 1로는 닫힌다). boot가 같고
     namespace 관측이 실패: 닫힘 기록 없음.
   - stop 없음, 비quiescent stop: 수거기의 닫힘 기록 없음.
   - "기록 없음"은 **수거기의 닫힘 기록**(`task.failed`·`task.unknown`)이 없다는 뜻으로 단언한다. `observe_for_managed` 등이 더하는
     관측 기록은 단언 대상에서 뺀다.
   - 동시 수거(두 프로세스)와 닫힘 append 직후 중단: 닫힘 기록이 정확히 하나.
   - fan-out에서 첫·중간 가지의 닫힘 결과가 마지막 가지의 성공에 가려지지 않음(F3 반환 계약).
   - 단일 경로: 닫힌 뒤, 그리고 `invalid_output` 닫힘 뒤 반복 `continue`가 기록을 늘리지 않고 Decision을 보고.
   - namespace만 다름: 수거기의 닫힘 기록 없음, 원래 namespace로 돌아가면 정상 수거.
4. **af-core 단위**: 손으로 만든 단일·fan-out 원장에서 recovery class를 단언한다.
5. **재생**: 이 저장소의 e2e 원장과 조정 세션의 실원장 집계에 씨앗 도구를 돌려, 같은 바이트의 원장에서 변화가 없음을 확인한다.
6. **문서**: parallel-fanout §10.5의 "단일 managed 경로는 바뀌지 않는다"를 갱신하고, §10.5의 판정 순서 문장("정지 증명(quiescent·
   boot epoch·namespace) → signal …")을 F5′에 맞게 고친다(boot 변경이면 원장 판정 뒤). F6을 택하면 namespace 검사 위치도 고친다.
   정본 §5에 `task.failed{cause: unknown}`의 뜻을 더한다.
7. **회귀**: fmt, clippy -D warnings, `cargo test --workspace`, example 시험, 영향 pytest 파일 단위. GitHub CI는 2026-12-02 전
   쓰지 않으므로 로컬 실행을 기록한다.

## 7a. 구현 기록 (2026-11-15)

- 닫힘의 반환: 수거기가 닫힘 기록을 쓰면(append 성공) stdout에 보고 줄을 내고 exit 2로 끝난다(`result: closed` 또는
  `closed_unknown`, `cause`/`reason`, `generation_preserved`). 거부(권한 없음)와 I/O 실패만 오류(stderr)다. 예외: fan-out의 `cancelled` 닫힘
  (`task.unknown{cancelled}`, SPEC 개정이 대체한 generation)은 미해결이 아니므로 지금처럼 exit 0 `result: cancelled`이고 `collected`에
  싣지 않는다. 단일 경로의
  `invalid_output` 닫힘도 같은 계약으로 바꿨다.
- 이미 닫힌 attempt를 다시 수거하면: fan-out은 rc 0 `already_collected`(기존), 단일 경로는 rc 0 `already_closed{cause}`(새;
  예전에는 "stop/result authority is unproven" 오류였다).
- 행과 채널의 계약:
  - 여러 가지 수거(`run-tasks --collect`에 `--task` 없음, 그리고 `continue`의 `collected`)는 가지마다 stdout 행이다. 거부도
    `refused` 행(run, task, attempt, result, message)이다. 수거할 가지가 하나뿐이어도 `--task` 없이 부르면 행이다.
  - 가지 하나 수거(`--task`)는 거부를 stderr 오류(exit 2)로 낸다.
  - `continue`는 닫힘·거부가 있으면 첫 줄 JSON에 `collected` 배열을 더한다. 없으면 보고 모양은 그대로다. 단일 경로가 `continue` 중
    스스로 닫은 것도 같은 행으로 싣는다.
  - `continue`가 수거 뒤 다른 단계에서 실패하면, 이미 한 수거의 `collected`를 stdout에 `{"collected":[…]}`로 먼저 내고 오류와
    종료 코드는 그대로 돌려준다.
- `--task` 없는 반복 수거: 수거할 가지가 하나도 없을 때만 적용된다.
  - launch된 가지가 모두 해결됐으면 rc 0 `{"result":"already_collected","tasks":[…]}` 한 줄이다. 아직 launch되지 않은 가지(의존
    대기)가 있어도 그렇다. 요약은 launch된 가지만 말한다.
  - 해결되지 않은 가지(stop 없음 또는 비quiescent stop)가 있으면 그 가지는 `refused` 행이고 rc 2다.
  - 수거할 가지가 하나라도 있으면 그 가지들의 행만 내고, 해결되지 않은 다른 가지는 행에 넣지 않는다(지금과 같다).
- 단일 경로 판정 순서: stop 검사 → host 관측 → worker `provider.error`(있으면 boot 변경이어도 기록 없이 Unknown) → namespace만 다름
  (안내, 기록 없음) → boot 변경이면 `task.failed{unknown}`.
- 알려진 표시 한계:
  - 예전에는 삼켜지던 기존 정지 상태(interrupted·escaped·output_truncated 표시 stop, 현재 작업 검사 실패)도 이제 `continue`의
    `refused` 줄로 매번 보인다. host 변경이 없는 run에서도 새 출력이다(8절의 후보 항목과 관련).
- 알려진 시험 한계: "boot 변경 닫힘은 generation을 읽지 않는다"는 S4 시험(generation 상위 디렉터리를 일반 파일로 바꾼 fixture)은
  필수 읽기 의존(읽기 실패가 닫힘을 막는 회귀)을 잡지만, 읽고 결과를 버리는 회귀(`fs::read(..).ok()` 같은 것)는 잡지 못한다.
  현재 코드는 boot 분기에서 generation·journal·handoff에 접근하기 전에 반환한다(`managed.rs` 단일 `collect`의 boot 변경 닫힘,
  fan-out `collect_branch`의 boot 변경 닫힘이 `matching_snapshot`·`Journal::open`보다 앞). 비례 원칙에 따라 시스템 호출 추적 guard는
  만들지 않는다.
- 호출자 영향(host 변경이 없는 run에서도 보이는 출력 변화):
  - `run-tasks --collect`를 `--task` 없이 부를 때, 수거할 가지가 하나뿐이어도 그 가지의 거부는 stderr 오류가 아니라 stdout의
    `refused` JSON 행이다(종료 코드는 그대로 2).
  - 모든 가지가 수거된 뒤 `--task` 없이 다시 부르면 rc 2 오류가 아니라 rc 0 `already_collected` 요약이다.
  - 단일 경로의 `invalid_output` 닫힘은 stderr 오류가 아니라 stdout 보고(exit 2)이고, 닫힌 뒤 다시 수거하면 rc 0
    `already_closed`다.
  - fan-out의 비소비 provider 오류 닫힘(`closed_unknown`)은 exit 2다(구현 중 한때 0이었으나 검토에서 고쳤다; main의 동작과 같다).

## 8. 다음 항목 후보 (이 메모와 무관, 기록만)

- timeout 뒤 exit 0인 worker가 `worker.exited{cause: completed}`로 기록된다(`managed.rs` `worker_exit_cause`, 코드에 KNOWN DEFECT로
  표시됨, orchestrate-mode §8). `completed`는 성공 관측이라 provider 오류 계수를 초기화한다. A′와도, 이 메모와도 무관하다.

- interrupted·escaped·output_truncated·spawn_errno가 표시된 quiescent stop: 수거기는 기록 없이 Unknown으로 거부하는데, fan-out
  recovery는 그 stop을 증명된 것으로 본다. host 변경 없이도 같은 종류의 이름 없는 정지일 수 있다. 확인이 필요하다.

## 9. 결정 요청

1. **F5′ + F3**(권고)을 구현할지. 또는 4의 닫힘을 F1(비소비·abort-only, 새 reason, af-core 변경)로 할지.
2. **namespace 변경**(특히 같은 boot의 영구 변경)을 어떻게 할지. F5′+F3만으로는 이름 없는 정지가 남는다.
   - (i) 받아들인다. 안내는 `continue`·`run-tasks --collect` 출력에만 나오고 `status`는 계속 `[continue]`다. 원래 namespace가
     영구히 없어진 경우에는 출구가 `abort`뿐이다(원래 namespace가 살아 있으면 거기서 수거할 수 있다).
   - (ii) F7만 더한다: CLI 동사만 생기고 recovery 표시는 그대로다(`status`는 `[continue]`). INV-9는 성립하지 않는다.
   - (iii) **F2′ + F7**을 더한다(권고; schema·af-core 변경). INV-9는 폐기 뒤의 전이와 출구 표시를 정의한다는 조건에서 성립한다.
     F5′ 다음 항목으로. (F7 + recovery 확장만으로도 출구 표시는 가능하나, 정상 run의 짧은 창에도 폐기 출구가 보인다 — 4절 F7.)
3. **F6**(fan-out 판정 순서에서 epoch·namespace 검사를 원장 판정 뒤로)을 별도 항목으로 열지.
