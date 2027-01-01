> 후속 정적 검토 원문이다. 마지막 lock 직후 재검사 지적도 이후 코드와 결정적 교체 시험에 반영했다. 현재 상태는 [구현 기록](COMMAND_IMPLEMENTATION.md)을 따른다.

---

검토를 마쳤습니다. 실제 빌드/테스트 실행은 하지 않았고, 지정된 경로의 소스와 테스트를 정적으로 읽어 판단했습니다.

**판정: 기존 finding 두 건은 닫혔고, 수정 범위에서 새로 차단할 실행/소유권 결함은 찾지 못했습니다.**

**Finding (1) hook bind 힌트 누락: 닫힘**
- `crates/af-cli/src/command.rs:36`의 `applied()`는 `bind=true`이고 결과가 Takeover일 때만 `next_command`/`binding_takeover`/`continue_receipt` 세 줄을 붙입니다. 실행 경로(`command.rs:549`, Io 재조회 `command.rs:562`, 최초/재오픈 lookup의 `payload.is_some()`)에서만 true가 되고, `--resolve-command`는 `lookup(..., None)`이라 JSON만 반환합니다 (`command.rs:310`, `command.rs:220`).
- hook 측 `receipted` 분기(`hook.rs:731-756`)는 verb가 continue이고 `--command`가 파싱되었으며, `continue_receipt` 마커가 `command_binding_receipt`로 ledger의 실제 Takeover receipt(ID, payload_digest, `receipt_valid`의 effects/prior head 재계산)와 일치하고 durability가 확인될 때만 참입니다. 그 뒤 `binding_takeover` 토큰이 ledger의 최신 attempt `attempt:nonce_digest`와 정확히 같아야 하므로(`hook.rs:745`) 오래된 receipt 재전달은 attempt 번호 불일치로 거부됩니다. 동일 attempt에 다른 세션 owner가 있으면 `hook.rs:751`에서 거부됩니다. 테스트 `test_receipted_takeover_binds_and_redelivery_keeps_the_same_attempt`가 lost-response 재바인드, 위조 마커, 구 receipt로 다음 attempt bind 시도, 최신 receipt로의 정상 bind를 모두 덮고, Codex unreported 경로도 별도 테스트가 있습니다.

**Finding (2) kit/selector 거부가 관측 후 Unknown: 닫힘**
- `command.rs:339-344`에서 kit 불일치와 Takeover의 `--worktree` 누락이 `drop(lock)`과 관측(`continue_cmd`) 이전에 `rejected`(2)로 반환됩니다. 관측 후 재검사(`command.rs:428`, `command.rs:473`)도 rejected로 분류되며 Unknown은 ledger 읽기/락/저장 IO에만 남습니다. 테스트 `test_missing_takeover_selector_and_kit_mismatch_are_rejected_without_observation`가 ledger 불변까지 확인합니다.

**runtime replacement 수정 검토**
- 관측 후 `open_run`으로 canonical path를 다시 열고 `same_directory`로 (dev,ino)를 비교해 다르면 `rejected`(runtime_replaced), 같으면 새 handle에 lock하고 이후 read/lookup/append/collect가 모두 새 `dir`을 사용합니다 (`command.rs:392-404`, `store.rs:83`). 테스트는 barrier 뒤 디렉터리를 교체하고 양쪽 디렉터리에 `command.applied`가 없음을 확인합니다. 올바른 수정입니다.

**추가 finding (낮음, 잔여 사항 1건)**
- 재오픈된 `fresh`를 여는 시점(`command.rs:392`)과 lock을 잡는 시점(`command.rs:404`) 사이에 디렉터리가 교체되면 `same_directory`는 통과하고 lock과 append가 옮겨진 구 디렉터리에 들어갑니다. `lock()`의 anchor 검사도 fd 기준 `statat`이어서 디렉터리 rename은 감지하지 못합니다. 다만 이 창은 관측 전체가 아니라 두 syscall 사이의 마이크로초 수준이고, 일반 `continue`의 open→lock 경로와 동일한 기존 성질이므로 이번 변경이 새로 만든 결함은 아닙니다. 차단 사유로 보지 않으며, 필요하면 lock 직후 `fresh`와 canonical path를 한 번 더 `same_directory`로 대조하는 정도로 좁힐 수 있습니다.

**최종 판정**: 승인 가능. 이전 두 finding은 코드와 테스트 양쪽에서 해소되었고, 새 재오픈 로직에서 잘못된 쓰기나 소유권 이전을 일으키는 구체적 결함은 확인되지 않았습니다. 위 판단은 테스트를 실행하지 않은 정적 검토 결과입니다.