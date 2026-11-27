# `design-change` 이슈 #166 — ADR-0007 v2 커스텀 워크플로우 phase 조합 (`afdesk/5`)

아래 본문은 `design/SPEC/IMPLEMENTER-GUIDE.md` §8(설계 변경 절차) Step 2 요건에 맞춰 `agentflow-desk` 저장소에 발행된 `design-change` 이슈 **#166**(`https://github.com/chonamdoo/agentflow-desk/issues/166`)의 원문이다.

```sh
gh issue create \
  --label design-change \
  --title "design-change: v2 커스텀 YAML phase 조합 선행 계약 및 GraphPin 확장 (ADR-0007, afdesk/5)" \
  --body-file design/SPEC/notes/design-change-adr-0007-custom-workflow.md
```

---

## (a) 한 줄 요약

`docs/adr/0007-openbot-custom-workflow-evaluation.md` Option (A)에 따라 v2 `af`에서 내장 7종 외 커스텀 YAML 1.2 phase 조합을 허용하려면, `compose::load()`의 `V19` 제한 해제뿐 아니라 `BundlePinned`/`GraphPin`에 `definition?: Graph`를 핀 고정하고 `State::graph()`(`af-core/src/next.rs`)가 이를 검증·복원하며 `afdesk/5` 능력 표지를 신설하는 선행 계약·모델 개정이 필요하다.

## (b) 재현 경로

1. **코드 갭 확인 (`agentFlow`):**
   - `crates/af-cli/src/compose.rs:84-102` (`compose::load`): `graph::builtin(id, version)`에 없는 그래프나 확장 결과가 내장 그래프와 다르면 `V19`로 거부한다.
   - `crates/af-core/src/next.rs:325-332` (`State::graph`): `V19`만 풀더라도 `State::graph()`가 `graph::builtin(&bundle.graph.id, bundle.graph.version)?`만 조회하므로, 커스텀 그래프 run은 첫 `next()` 폴드에서 `None`(`bundle_invalid`)으로 즉시 실패한다.
   - `crates/af-core/src/record.rs:1553-1569` (`GraphPin`): `digest_source`와 `digest_expanded`는 있으나 커스텀 그래프 구조 자체(`definition`)를 핀 고정할 선택 필드가 없다.
2. **정형 모델 검증 (`design/model/src/bin/custom_workflow_model.rs`, 모델 14):**
   ```sh
   cargo run --release --manifest-path design/model/Cargo.toml --bin custom_workflow_model | diff -u - design/model/custom_workflow_output.txt
   cargo run --release --manifest-path design/model/Cargo.toml --bin custom_workflow_model -- --trace
   ```
   - `BASE14`(모든 불변식·게이트 활성): `360` 상태, `714` 전이, `반례 0`, `순환=0`.
   - 단일 기능 절제 변이 `15 / 15` 검출 (`no_v14_rounds_cap`→`I3`, `no_v14_prestart_guard`→`I3`, `no_commit_gate`→`I1`, `no_terminal_lock`→`I2`, `no_step0_snapshot_pin`→`I4`, `no_bundle_pin`→`I4`, `no_pin_digest_check`→`I4`, `worker_self_approve`→`I5`, `no_approval_gate`→`I5`, `no_v12_stage_guard`→`I6`, `no_v12_approval_guard`→`I6`, `no_v21_guard`→`I6`, `no_v07_forward_dag`→`I3`, `no_kit_cap_guard`→`I7`, `no_kit_upgrade_block`→`I7`).

## (c) 닿는 계약의 절 (`design/SPEC/CONTRACTS.md`)

- **§2.1 (run 원장):** `bundle.pinned.graph` (`GraphPin`)에 선택 필드 `definition?: Graph`(`#[serde(default, skip_serializing_if = "Option::is_none")]`) 추가(내장 7종 그래프는 `None` 생략으로 바이트 동치 유지). `State::graph()`가 `definition` 존재 시 파싱·`graph::expand`·`V01`–`V18`/`V20`–`V21`(정책 해석값 포함 `V14` `rounds_max <= 10`) 재검증·`digest_expanded` 일치 확인 후 복원하고, 불일치 시 `Blocked::BundleInvalid`로 fail-closed 처리. Stage-1 `V12`에 따라 `Kind::Approval`은 내장 보고 그래프(`figure-out`/`doc-stage1`) 전용(`I5`)으로 유지하고 커스텀 PR 흐름은 `review → spec_check → done`으로 완료한다.
- **§3.4 (`af start`):** 0단계(제어 원장·run 원장 기록 전)에서 선택자·엄격 v2 YAML 1.2 + `V01`–`V18`·`V20`–`V21`(`V07`, Stage-1 `V12`의 `stage > 1`/커스텀 `Kind::Approval` 금지, 정책 해석값 포함 `V14`, `V21`, `verify.error -> @blocked`) 정적 검증(실패 시 종료 코드 `2` `composition_invalid`, 무기록) 후 `afdesk/5` 능력 표지를 확인한다(§25.4: `< afdesk/5` kit + 미완료 run 없음 + 기계 `afdesk/5`면 자동 갱신, 미완료 run 있으면 `78` `kit_upgrade_blocked`, 기계/relay 미지원이면 `78` `kit_too_old`). 통과한 0단계 검증 스냅샷은 `start.requested` 이후 디스크를 재읽기하지 않고 genesis `bundle.pinned.graph.definition`으로 직접 고정한다(`I4`).
- **§7.2 · §7.5 · §19 (`POST /api/af/start`, `af-board/1` 및 표면 중립성):** `POST /api/af/start`의 결정적 거절 HTTP 계약(`composition_invalid` → `422`, `kit_too_old`/`kit_upgrade_blocked` → `409`, 판별 `AfOperationResult.diagnostic`)을 `server-rs` Wave 2 / `af-shadow-verifier` 기준으로 고정한다. 커스텀 조합에서도 `actions[].argv` 조립 금지 및 `AF_HUMAN_SURFACE=1` 유지; 커스텀 조합 메타는 진단 필드에만 둔다.
- **§11 (거부와 오류의 코드):** `composition_invalid` (종료 코드 `2`) 등재.
- **§14 · §23 · §25.4 (`kit` 능력 표지 및 relay):** `afdesk/5` 추가(커스텀 조합 시작은 §25.4 자동 갱신 또는 `78` fail-closed, `bundle.pinned.graph.definition`이 있는 커스텀 run 대상 **모든 relay 동사**에 `afdesk/5` 필수, 내장 7종 그래프는 `afdesk/1..4` 하위 호환 유지).
- **§26.1 (단일 코어 경계):** P4.5 비코딩 워크플로우(`p45-workflows.ts` / `WorkflowRunner`)는 코딩 커스텀 YAML을 실행·대체하지 않으며 코딩 위임은 계속 `af_delegate` → `af start` 경유만 허용한다.

## (d) 영향받는 패키지

- **`agentFlow` (후속 구현 PR 1):** `crates/af-core` (`record.rs`, `next.rs`, `graph.rs`), `crates/af-cli` (`compose.rs`, `start.rs`, `main.rs`, `decl.rs`), `crates/af-install` (`kitjson.rs` `afdesk/5`)
- **`agentflow-desk` (후속 구현 PR 2):** `app/packages/contracts` (`af-diagnostics.ts`, `api.ts`), `app/apps/server/src/af/` (`routes-schemas.ts`, `tools.ts`, `control-bridge.ts`, `pm-af.ts`; `invoke.ts` 단일 spawner 불변), `app/apps/server/src/routes/af.ts`, `app/apps/server/src/bots/p45-wiring/adapters.ts`, `app/apps/web/src/lib/api/http.ts`, `server-rs/crates/af-desk-server` (Wave 2 `POST /api/af/:op` 패스스루 및 `af-shadow-verifier` 0-mismatch)

## (e) 고장 모델(계약 §0)의 안인가 밖인가에 대한 판단

**고장 모델 안(in-model)이다.**
- 근거: `GraphPin.definition`은 시작 시 1회 `bundle.pinned` 원장 레코드에 불변 기록되며 런타임 디스크 YAML 수정(`Y_DRIFTED`)과 무관하다(모델 14 `I4`). `abort.intent` 공개 + `commit.gate` 배타 잠금(`I1`), 끝 상태 단조성(`I2`), 범위 밖 `af reconcile` 수렴(`C`)에 새로운 비원자적 단계나 외부 lock을 추가하지 않으며, 구버전 kit은 relay 전 `afdesk/5` 검사로 `78` fail-closed(`I7`) 된다.

## (f) 채택 대안 및 범위 제한

- `docs/adr/0007-openbot-custom-workflow-evaluation.md` Option (A)를 채택하되 **Stage-1에서는 v2 YAML 1.2(`Kind` 17종 / `EdgeClass` 5종) 조합 전용**으로 범위를 제한한다(`V07` forward DAG, `V12` stage-1 노드 게이트, `V14` `rounds_max`/`fuel_bound`, 사람 전용 `Approval` 모두 유지).
- v1 참조 YAML(`default.yaml`, `full-feature.yaml`)의 자유 `routes`/`pause_after` → v2 정규화 변환기는 별도 후속 작업으로 분리한다.

Relates to #1
