> 최초 검토 원문이다. 지적 두 건은 수정·실행 검증 후 후속 검토에서 해소됐다. 현재 상태는 [구현 기록](COMMAND_IMPLEMENTATION.md)을 따른다.

---

검토를 마쳤다. 읽기 전용으로 코드와 정본 §6만 읽었고, 빌드·테스트·CLI 실행은 하지 않았다. 아래 판단은 전부 코드 독해에 근거하며, `tests/test_command_receipts.py`의 통과 여부는 확인하지 않았다.

**전체 인상.** 핵심 계약은 대체로 지켜져 있다. 같은 ID·digest의 재전달은 관측 전에 receipt를 돌려주고(`command.rs:277-286`), 다른 payload는 Conflict, head 이동은 Superseded, 세 레코드는 한 번의 rename으로 확정되며(`store.rs:552-605`), rename 뒤 dirsync 오류는 reopen 후 `confirm_durable` 실패 시 Unknown을 보존한다. `receipt_valid`는 effect 연속성, 원래 head, nonce digest, task, attempt, principal을 prior ledger 기준으로 재검증한다. principal은 JSON이 아닌 `principal::of_run`에서 유도된다. 그러나 takeover 쪽에서 실제로 깨지는 반례가 하나 있다.

## Finding 1 (높음): command 경로 takeover가 만든 attempt는 어떤 세션도 bind할 수 없다

- **원인.** legacy `--take-over`는 stdout에 `binding_takeover: <attempt>:<nonce_digest>` 줄을 낸다(`lifecycle.rs:1122-1125`, `1398-1400`). bind hook은 `cause=takeover`인 최신 attempt를 오직 이 줄로만 bind한다(`hook.rs:725-748`). command 경로는 `attempt.reserved{cause: takeover}`를 쓰지만 stdout은 JSON receipt 한 줄뿐이고 `status_json`도 `binding_takeover`도 없다(`command.rs:36-38`, `403-407`).
- **반례.** `continue --worktree int-X --command t.json`이 applied 되면 attempt N+1은 `latest.takeover == true`다. 그 호출의 PostToolUse는 `next_command`가 없어 `Verdict::Allow`로 끝난다(`hook.rs:625-627`). 이후 새 세션의 일반 `continue --worktree int-X`는 `hook.rs:743-748`에서 "reserved by a take-over; bind it with the binding_takeover line"으로 거부된다. `carried_owner`도 takeover면 None이다(`binding.rs:185-187`). 결과적으로 attempt token이 어느 세션에도 전달되지 않아 render가 막힌다(`lifecycle.rs:1348-1358`, `render_cmd.rs:92-94`). 복구 수단은 legacy `--take-over`를 다시 돌리는 것뿐이며, 이는 receipt가 막으려던 이중 회전이다.
- **테스트 공백.** `test_command_receipts.py`는 hook 경로를 전혀 호출하지 않으므로 이 상태를 보지 못한다.

## Finding 2 (중하): 관측 단계 실패가 전부 Unknown으로 분류되고, kit 검사가 그 뒤에 있다

- `continue_cmd(observe_only)`의 모든 `Err`를 `"unknown"` rc 1로 되돌린다(`command.rs:303-309`). 관측 `continue`는 kit 불일치를 rc 2로 거부하므로(`lifecycle.rs:745-755`) 다른 kit에서 온 요청은 `rejected`가 아니라 `unknown`이 되고, `command.rs:334-336`의 kit 검사는 그 경우 도달 불가다.
- 정본 §6은 Unknown을 저장 모호성·receipt 결속 손상에 한정한다(`agent-flow-v2-design.md:222`). 결정적 거부가 Unknown이 되면 클라이언트는 resolve → not_started → 재시도를 반복한다.
- 같은 맥락에서 takeover의 `--worktree` 누락 검사(`command.rs:379-381`)도 관측 뒤에 있어, 결국 rejected 될 요청이 관측 레코드 기록과 ended run의 claim 해제(`lifecycle.rs:842-852`)를 먼저 일으킨다.

## 최종 판정

**변경 요청.** approve action 한 건은 범위 안에서 계약대로 동작한다고 판단하지만, takeover action은 Finding 1로 인해 회전 뒤 소유권 이전이 불가능하여 현재 형태로는 출시할 수 없다. Finding 2는 상태 분류 정합성 문제로 함께 고치되 차단 사유는 아니다. 두 발견 모두 미실행 코드 독해에 근거하므로, 수정 전 Finding 1은 hook bind 이벤트를 포함한 통합 테스트로 재현해 확인하는 것이 맞다.