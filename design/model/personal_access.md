# 개인 계정의 철회·승인·웹 인계 모델 (#1999)

## 무엇을 검증했나

기준 커밋 `00e45a5f7`에서 세 동작을 확인했다.

- `af-desk-db/src/bot_workflows.rs`의 `execute_steps`는 `connector_read`를 `E_WF_CONNECTOR_UNWIRED`로 거절한다.
- `af-desk-db/src/connectors.rs`의 `claim_outbound_send_approval`은 연결, 봇, 실행, 정책 버전과 내용을 대조하고 트랜잭션에서 승인을 소비한다.
- `af-desk-server/src/features/browser_live/mod.rs`의 `bot_slot`은 봇 식별자로 실행 중인 세션을 찾는다.

경로는 모두 `server-rs/crates/` 아래다. 이 모델은 세 동작을 개인 계정으로 확장할 때 [계약 §26.10](../SPEC/CONTRACTS.md)이 요구하는 안전 조건을 검증한다. 아직 연결하지 않은 기능의 동작이나 실제 사고를 입증하지 않는다.

## 탐색 범위

고정한 요청 한 건과 이미 승인받은 외부 변경 한 건에서 시작한다. 승인 소비를 두 실행자가 경쟁한다. 상태가 바뀌는 모든 사건 순서를 폭넓게 탐색하고, 같은 상태는 다시 전개하지 않는다. 위반 종류마다 가장 짧은 경로 하나를 보존한다.

- `Original`은 요청 당시 권한이다. 한 번이라도 철회한 뒤 다시 허용하면 `Renewed`다. 이후 몇 번을 재허용해도 이 요청은 더 이상 유효하지 않다. 새 요청은 새 탐색에서 시작한다.
- `pending`은 회신 대기, `buffered`는 공개를 기다리는 이전 결과의 존재다. 철회 후 도착한 공개 요청을 재현하기 위해 참조 유무만 남긴다. `cached`는 저장한 결과, `visible`은 현재 화면 공개를 뜻한다. 모델에는 계정 원문이 없다.
- `claims`의 두 비트는 변경 권한을 얻은 실행자다. `Dispatch`는 외부로 내보내는 시점이다. 결과를 잃어도 보낸 횟수는 줄지 않는다. 확인 전에는 기존 승인을 다시 쓰지 못한다. 별도 수명 모델에서 결과 확인과 새 승인 발급의 순서를 검사한다.
- `Owner`는 직접 인증, `Locked`는 조작 중지 상태다. `Observe`는 봇에 대한 화면 공개를 나타낸다. 계정 전환이나 다른 출처로의 이동 뒤 원래 작업의 제어권을 돌려주지 않는다.

`Revoke`는 권한 철회와 §26.3의 Desk 긴급 중단이 이 요청에 미치는 공통 효과를 나타낸다. `Regrant`는 권한 재허용 또는 중단 해제다. `estop_epoch`가 달라졌으면 이전 요청으로 돌아갈 수 없다. `BeginRead`는 전송 경로에 요청을 넘기는 시점이다. 그 뒤의 네트워크 처리는 멈추지 못하더라도 늦은 응답을 버린다. 코딩 실행의 중단 순서는 바꾸지 않았다. 기존 [중단 모델 결과](output.txt)와 [게이트 모델 결과](gates_output.txt)를 다시 실행해 두 파일의 내용이 같음을 확인했다.

`observed`는 봇이 현재 화면을 보고 있는 상태다. 잠그거나 소유자에게 제어를 넘기면 즉시 해제한다. 화면 캡처와 전송은 별개 사건으로 모델링하지 않았다. 잠금 전에 만든 화면이 잠금 후에 전달되지 않는지는 PA12의 실제 화면 시험에서 확인한다. `Dispatch`와 `Retry`는 이미 전송한 횟수가 0인지 같은 조건으로 검사한다. 중복 전송의 가장 짧은 반례는 연속 전송이다. 응답 유실 뒤의 재시도는 `response_loss_never_permits_retry`에서도 따로 확인한다.

## 연결을 해제하고 다시 연결하는 순서

소유자가 결정한 두 조건은 `lifecycle.rs`에서 별도로 검사한다. 같은 소유자가 동일한 서비스 계정으로 같은 작업을 다시 요청하는 경우를 고정했다. 두 모델의 상태 수를 전체 조합 수로 해석하지 않는다.

- `ChangePermission → Revoke → CleanupFailed → Reconnect → Revoke → CleanupOk`에서 예전 화면의 권한 버전이 달라도 원래 연결은 즉시 차단된다. 정리 실패 뒤 재요청해도 새 연결은 유지한다.
- `Dispatch → LoseReply → Revoke → CleanupOk → Reconnect → AskAgain`에서 연결과 요청 식별자가 바뀌어도 재승인을 거절한다. `ConfirmSent`이면 계속 거절하고 `ConfirmAbsent`일 때만 새 승인을 허용한다. 계정 식별자의 신뢰성과 실제 외부 결과 대조는 PA13~15에서 검증한다.

## 개인 로그인 복귀와 제공자 권한 취소 (#2031)

`oauth.rs`는 로그인 한 건과 추가 연결 한 건을 검사한다. 유효한 응답을 받을 수 없던 경로를 `NoReceiver`로 보존했다. 정상 경로는 25개 상태와 44개 전이에서 반례가 없다. 검사를 하나씩 제거한 12가지 경우에는 각각 예상한 반례가 나온다.

- `Return → Complete → Refresh → Local → Reply` 뒤에는 갱신 응답으로 연결이 되살아나지 않는다.
- `Return → Complete → Preview → AddSibling → Confirm`에서는 확인한 영향 범위가 달라져 원격 요청이 나가지 않는다.
- `FakeError`는 수신기를 닫지 않는다. `Refresh → Confirm` 중 최신 인증값을 모르면 즉시 닫고 원격 요청은 생략한다. 미리보기 만료·다른 주체·권한 버전은 PA03의 서버 시험 범위다.
- `Return`은 정해진 주소의 유효한 응답이다. 실제 포트, 주소, PKCE, 계정 확인과 비밀 저장은 서버 시험에서 검증한다.

## 반례 재현

```sh
cargo test --manifest-path design/model/Cargo.toml --bin personal_access_model
cargo run --release --manifest-path design/model/Cargo.toml --bin personal_access_model
```

수정 전 권한이 켜졌는지만 확인하면 `BeginRead → Revoke → Regrant → Reply`에서 이전 결과가 저장된다. 응답을 받은 뒤 늦게 표시하는 순서도 따로 검사한다. [실행 결과](personal_access_output.txt)에서 `All`과 `Lifecycle None`은 각각 위반 0종이어야 한다. 아래 검사 중 하나를 제거할 때마다 해당 위반만 나타나야 한다. 다르면 실행이 실패한다.

| 제거한 검사 | 검출할 위반 | 실제 경로의 후속 검증 |
|---|---|---|
| RequireOldVersion | 권한 변경 직후 철회 거부 | PA02에서 이전 버전으로 철회한다. |
| DiscardCleanup | 정리 실패 뒤 재시도 근거 유실 | PA02에서 중간 정리 오류를 재현한다. |
| DeleteReplacement | 이전 연결 정리 중 새 연결 삭제 | PA02·03에서 같은 계정을 재연결한다. |
| ConnectionLocal | 재연결 후 중복 승인 | PA13~15에서 연결 ID를 바꿔 다시 요청한다. |
| Save · Show | 철회한 결과 저장 · 표시 | PA02·05·06에서 회신과 화면 전달 사이에 철회한다. |
| Claim · Send | 중복 승인 소비 · 철회 후 발송 | PA13에서 기기 두 대의 동시 승인과 발송 직전 철회를 검증한다. |
| Retry | 같은 효과의 중복 전송 | PA14·15에서 외부 처리 뒤 연결을 끊고 다시 시작한다. |
| Origin · ResumeOwner | 출처 · 계정 변경 후 재개 | PA11·12에서 실제 브라우저의 출처 이동과 계정 전환을 확인한다. |
| Lock | 사용자가 인증하거나 입력이 잠긴 동안 화면 공개 | PA12에서 합성 인증 화면이 모델·스트림·저장소에 남지 않는지 확인한다. |

기한, 디스크 내구성, 운영체제의 기기 권한, 공급자 응답 형식, 화면 가림과 장애 후 진행 가능성은 이 유한 모델의 범위 밖이다. PA16~20에서 실제 클라이언트와 호스트의 중단·복구를 대조한다.
