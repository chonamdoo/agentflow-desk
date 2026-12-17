# #1743 방 발신자 모델

[ADR-0036 §7](../../docs/adr/0036-room-communication-delivery-and-completion-boundaries.md)의 F안을 두 가지로 비교했다. 이 모델은 계약 개정 전의 제안이다. 실제 서버 권한 상승이나 실서버 시험 통과를 뜻하지 않는다.

## 경계와 판정

- 서버가 이미 확인한 발신자와 방을 입력으로 받는다. 역할과 식별자를 함께 보존한다. 인증하지 못한 요청은 이 단계로 넘기지 않는다. 구체적인 세션 권한과 역할의 대응은 아직 정하지 않았다.
- 메시지 표시는 확인한 역할과 식별자에서만 파생한다. 예를 들어 게스트 `writer-a`의 본문에 적힌 이름은 인증 근거가 될 수 없다. 재시작 뒤 발신자를 확인할 수 없는 대기 항목은 보류한다.
- 소유자 자동 실행 분기는 해당 소유자의 일반 글에만 연다. 봇 표기, 다른 역할, 인계 표시, 자동 실행 해제는 이 분기를 닫는 데만 쓴다. 실제 실행은 기존 권한 검사를 따로 통과해야 한다.
- 카드 승인 권한은 기존 검사 결과를 유지한다. 메시지를 표시하거나 자동 실행 분기에 들어가도 승인 권한이 생기지 않는다.
- 대기열에서 꺼낼 때와 실행 직전에 각각 권한과 대상을 확인한다. 같은 요청을 다시 받으면 실행하지 않는다. 명시적 재개는 같은 주체와 방, 같은 요청, 미실행 확인 등 [계약 §39](../SPEC/CONTRACTS.md)의 모든 검사를 통과한 경우만 가정한다.

## 비교

| 본문과 인증 정보가 다른 경우 | 장점 | 비용 | 16,000개 조합 중 거절·보류 |
|---|---|---|---|
| `RejectMismatch` 거절 | 잘못된 역할을 보낸 클라이언트가 오류를 인지한다 | 구형 앱이 소유자로 고정해 보내면 정상 글도 거절될 수 있다 | 13,696 |
| `Normalize` 인증 정보로 교체 | 구형 앱이 보낸 글도 보존한다 | 원래 요청과 표시가 달라지고 입력 오류를 놓칠 수 있다 | 3,400 |

두 안 모두 비어 있거나 생략된 역할은 인증 정보로 채운다. 잘못된 형식은 거절한다. 표의 수치는 조합 수이며 실제 트래픽의 비율과 다르다. 두 안에서 정상 소유자 분기 각 24건을 확인했다. 비소유자 분기 진입과 다른 반례는 모두 0건이었다.

## 재현

```sh
cargo run --locked --release --manifest-path design/model/Cargo.toml --bin room_sender_model -- --trace
cargo run --locked --release --manifest-path design/model/Cargo.toml --bin room_sender_model | diff -u - design/model/room_sender_output.txt
```

[모델](src/bin/room_sender_model.rs)은 확인된 발신자 5명, 역할 입력 8종, 봇 식별자 표기 5종, 인계·자동 실행·승인 권한 8조합, 전송 경로 10종을 조합한다. 봇 식별자 하나를 적는 세 표기는 모두 `bot-a`를 가리킨다. 서로 다른 봇을 함께 적는 입력도 포함한다. 각 경로는 하나의 확인 결과를 대표한다. 동시 실행이나 DB 트랜잭션 자체는 모델링하지 않는다.

`--trace`는 각 대안에서 15개 변이의 첫 반례를 출력한다. 본문만 보는 `BodyOnly`는 게스트의 글에서 소유자 분기를 연다. `OverwriteWriter`는 재시작 뒤 `writer-a`를 소유자로 바꾼다. 나머지 변이는 발신자 복원, 두 권한 검사, 재접수와 재개, 승인 권한 분리, 정상 소유자 동작을 확인한다.

## 구현 대조 범위

`460a2fa5f`에서 다음 경계를 확인했다. 현행 본문 판정은 변이에 반영했다. 새 판정이 구현됐다는 의미는 아니다.

- `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`의 `room_sender`, `is_owner_room_message`, `room_delivery_action`에서 인증 주체 결합, 본문 분기, 재개 검사를 대조했다.
- `server-rs/crates/af-desk-db/src/rooms.rs`의 `canonical_sender_role`, `canonical_sender_bot_id`, `origin_class_taint`가 받는 역할과 발신자 값을 확인했다. 표시 문자열과 오염 표시는 별도로 모사하지 않는다.
- `server-rs/crates/af-desk-server/src/room_runner.rs`의 `execute_room_chain`에서 대기열 권한 재검사 경계를 확인했다.

계약 단계에서 앱별 기존 입력과 역할 대응을 확인하고 두 대안 중 하나를 명시해야 한다. 이후 실서버에서 비소유자 글의 표시와 자동 실행 0건, 정상 소유자 전송, 대기열 재시작 뒤 원 발신자를 각각 검증한다.
