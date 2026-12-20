# #1743 방 발신자 모델

[ADR-0036 §7](../../docs/adr/0036-room-communication-delivery-and-completion-boundaries.md)의 F안과 확정 계약 [§39.5–6](../SPEC/CONTRACTS.md)을 검증한다. 서버는 `Normalize`(인증 정보로 교체 + 보정 시 실행 보류 및 소유자 명시 재개)를 채택했다(#1796).

## 경계와 판정

- 서버가 이미 확인한 발신자와 방을 입력으로 받는다. 역할과 식별자를 함께 보존한다. 인증하지 못한 요청은 이 단계로 넘기지 않는다.
- 메시지 표시는 확인한 역할과 식별자에서만 파생한다. 예를 들어 게스트 `writer-a`의 본문에 적힌 이름은 인증 근거가 될 수 없다. 재시작 뒤 발신자를 확인할 수 없는 대기 항목은 보류한다.
- 소유자 자동 실행 분기는 해당 소유자의 일반 글에만 즉시 연다. 봇 표기, 다른 역할, 인계 표시, 자동 실행 해제는 즉시 실행 분기를 닫는다. `Normalize`에서 역할·봇 별칭이 보정된 소유자 일반 글은 `Direct`·`Restart`에서 실행 보류(`held=true`, `executionHold`)로 보존하고, 같은 주체·방·권한 검증을 통과한 `ExplicitResume`에서만 실행을 연다. 비소유자·인계·자동 실행 해제 글에는 보류 권리와 재개를 부여하지 않는다.
- 카드 승인 권한은 기존 검사 결과를 유지한다. 메시지를 표시하거나 자동 실행 분기에 들어가도 승인 권한이 생기지 않는다.
- 대기열에서 꺼낼 때와 실행 직전에 각각 권한과 대상을 확인한다. 같은 요청을 다시 받으면 실행하지 않는다. 명시적 재개는 같은 주체와 방, 같은 요청, 미실행 확인 등 [계약 §39](../SPEC/CONTRACTS.md)의 모든 검사를 통과한 경우만 가정한다.

## 비교

| 본문과 인증 정보가 다른 경우 | 장점 | 비용 | 16,000개 조합 중 입력 거절·연결 정보 유실 |
|---|---|---|---|
| `RejectMismatch` 거절 | 잘못된 역할을 보낸 클라이언트가 오류를 인지한다 | 구형 앱이 소유자로 고정해 보내면 정상 글도 거절될 수 있다 | 13,696 |
| `Normalize` 인증 정보로 교체 + 보류·명시 재개 (채택) | 구형 앱이 보낸 글도 보존하고 보정 글은 소유자 확인 뒤에만 실행한다 | 보류 기록과 `delivery-status`·`resume-delivery` 서명 검증이 필요하다 | 5,920 |

두 안 모두 비어 있거나 생략된 역할은 인증 정보로 채운다. 잘못된 역할 형식이나 한 요청에서 서로 충돌하는 봇 식별자는 두 안 모두 거절한다. 표의 마지막 열은 입력을 거절하거나 발신자를 복원하지 못해 판정값이 없는 경우만 센다. 판정 뒤 권한 철회, 중복 전달, 다른 세션의 재개 요청으로 자동 실행을 막은 경우는 제외한다. `RejectMismatch`는 정상 소유자 분기 24건(`held=0`), `Normalize`는 정상 소유자 분기 24건 + 보정 소유자 명시 재개 48건 = 72건과 실행 보류 96건을 확인했다. 비소유자 분기 진입과 다른 반례는 모두 0건이었다.

## 재현

```sh
cargo run --locked --release --manifest-path design/model/Cargo.toml --bin room_sender_model -- --trace
cargo run --locked --release --manifest-path design/model/Cargo.toml --bin room_sender_model | diff -u - design/model/room_sender_output.txt
```

[모델](src/bin/room_sender_model.rs)은 확인된 발신자 5명, 역할 입력 8종, 봇 식별자 표기 5종, 인계·자동 실행·승인 권한 8조합, 전송 경로 10종을 조합한다. 봇 식별자 하나를 적는 세 표기는 모두 `bot-a`를 가리킨다. 서로 다른 봇을 함께 적는 입력도 포함한다. 각 경로는 하나의 확인 결과를 대표한다. 동시 실행이나 DB 트랜잭션 자체는 모델링하지 않는다.

`--trace`는 `RejectMismatch`의 18개 변이와 `Normalize`의 21개 변이(보정 글 자동 실행 `AutoRunCorrected`, 보정 글 명시 재개 차단 `SuppressCorrectedResume`, 비대상 보류 부여 `HoldIneligible` 포함)의 첫 반례를 출력한다. 모든 조합에서 입력 형식과 발신자 일치 여부에 따라 판정값이 있어야 하는지 확인한다. 잘못된 역할 허용, 충돌하는 봇 식별자 허용, 불일치 정책 뒤집기를 각각 검사한다. 본문만 보는 `BodyOnly`는 게스트의 글에서 소유자 분기를 연다. `OverwriteWriter`는 재시작 뒤 `writer-a`를 소유자로 바꾼다. 나머지 변이는 발신자 복원, 두 권한 검사, 재접수와 재개, 승인 권한 분리, 정상 소유자 동작을 확인한다.

## 구현 대조 범위

`a209a7c74`에서 다음 경계를 대조했다(#1796 구현 반영).

- `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`의 `room_sender`, `is_owner_room_message`, `RoomSender::normalize`, `room_delivery_action`에서 인증 주체 결합, 본문 정규화, 보류·재개 검사를 대조했다.
- `server-rs/crates/af-desk-db/src/room_sender.rs`의 `VerifiedPost::may_start`, `record_hold`, `DeskDb::held_action`과 `rooms.rs`의 `send_verified_room_request`, `canonical_sender_role`, `canonical_sender_bot_id`를 대조했다.
- `server-rs/crates/af-desk-db/src/room_summary.rs`의 `eligible_head`·`QueueAuthorityScope`와 `server-rs/crates/af-desk-server/src/room_runner.rs`의 `execute_room_chain`에서 대기열 권한 재검사 경계를 대조했다.

## 모델 밖 경계

- 서버 `RoomSender::normalize`는 모델의 역할·봇 별칭 축 외에도 `authorRef` 불일치와 `originClass: "system"`을 `corrected=true`로 판정해 같은 보류·명시 재개 경로로 보낸다.
- 서버 `record_hold`는 `clientMessageId`가 없거나 대상을 해석하지 못하거나 대상 봇이 비활성이거나 `messageId`가 없으면 보류 기록을 남기지 않고 종료한다(실행 0건, §39.6 실패-닫힘). 모델은 보정된 소유자 일반 글에 유효한 요청 키와 활성 대상이 있다고 가정한다.
- 표시 문자열과 연쇄 오염·권한 상한(`origin_class_taint`, `taint=1`, `authority_ceiling<=1`)은 별도로 모사하지 않고 서버 시험에서 검증한다.
