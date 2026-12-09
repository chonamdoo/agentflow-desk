# Anneal Lean 4 Formal Verification (Class B Gate)

Local / opt-in Linux formal verification harness using [`google/anneal`](https://github.com/google/anneal) pinned at commit `05c55059cca9179c9baf5210f372acf58c834e87` with Lean `v4.35.0` and pinned Rust toolchain `2026-05-31` (`f8a08b688cbe60acc386ed1fbd1b7cbaaf5576b1`).

## Proven Target (Zero Duplication)

- Production source: `server-rs/crates/af-desk-server/src/orchestration/hold_gate_scalars.rs`
- Production callers: `GlobalHoldGate::{note_estop_observation, activate, release_pause}` in `server-rs/crates/af-desk-server/src/orchestration/fleet_projector.rs`
- Verification package: `design/anneal/hold_gate_scalars/{request.json,Spec.lean,Proof.lean}` (`scope: crate`)
- Second package (`dc3`, #616): `design/anneal/decision_grounding_scalars/` proves `server-rs/crates/af-desk-server/src/decision_grounding_scalars.rs`; see its README.

### Universally Proven Invariants (`Spec.specs`)

1. All 4 crate bodies satisfy whole-crate `BodyVerified` (UB-free and total termination across all valid `u8`/`u64`/`bool` inputs via `Anneal.AiPcc.MirPcc`).
2. `can_activate_generation`: universally rejects `generation == 0`, `generation == last_generation`, and `generation < last_generation`, and universally accepts `last_generation < generation` across all `BitVec 64` inputs.
3. `should_record_estop_observation` & `should_apply_estop_observation`: universally accept `has_seen == false`, universally reject `estop_epoch < seen_epoch`, universally preserve the equal-epoch rules (no re-recording; re-apply iff `active && seen_active && !has_active_hold`), and universally accept `seen_epoch < estop_epoch` across all `BitVec 64` and `Bool` inputs.
4. `classify_pause_release`: universally maps `HOLD_MODE_NONE` (`0`) to `PAUSE_RELEASE_ERR_NOT_ACTIVE` (`1`), `HOLD_MODE_CANCEL` (`1`) to `PAUSE_RELEASE_ERR_CANCEL_NEEDS_DRAIN` (`2`, non-bypass across all `BitVec 64` epochs), `HOLD_MODE_PAUSE` (`2`) to `PAUSE_RELEASE_ERR_STALE_ESTOP` (`3`) for `observed_estop_epoch <= hold_epoch` and `PAUSE_RELEASE_OK` (`0`) for `hold_epoch < observed_estop_epoch`, and all `mode_tag >= 3` (`BitVec 8`) to `1`.

## Verification Policy & Scope

- **Current status:** `tools/check-anneal.sh` is a **local / opt-in Linux formal gate** (not yet wired into `.github/workflows/**` or `tools/check-adr-ci.sh` while GitHub Actions is paused and `.github/workflows/**` is frozen under `ADR-0029 §4`). PRs modifying `hold_gate_scalars.rs` or `design/anneal/` must run `bash tools/check-anneal.sh` locally and attach the Receipt Schema v3 summary (enforced today as a manual review policy; once GitHub Actions resumes and `ADR-0029 §4` lifts, wire `tools/check-anneal.sh` into Linux CI).
- **Unstable feature flags & Stage-0 alpha caveats:** Verification passes `--allow-anneal-unstable capture_alpha,mir_ast,mir_semantics` to `cargo-anneal inspect`; Stage-0 receipts record `correspondence=inapplicable` (source-to-binary Pass 2 correspondence is decoupled) and `linux_landlock_seccomp` ExecSeal Tier 2 containment (shared host PID/mount metadata inside Linux).

## How to Run

```bash
bash tools/check-anneal.sh
```

- On **Linux (`x86_64` / `aarch64`)**: verifies directly with `anneal-rustc-capture`, Lean `v4.35.0` inside `ExecSeal`, and `cargo-anneal inspect --require-untainted --require-crate-scope --require-containment --verify-artifacts --require-exact-artifacts --allowed-axioms propext,Quot.sound --allow-anneal-unstable capture_alpha,mir_ast,mir_semantics`.
- On **macOS (`arm64`)**: boots a `mounts: []` (zero host filesystem mounts, verified both via `limactl list` `Config.Mounts` and inside guest `mount`) Lima Linux `vz` VM (`af-anneal`) using a pinned Ubuntu 24.04 minimal cloud image digest, streams only `tools/check-anneal.sh`, the `request.json` proof directory, and the declared `source_files` via `tar` over stdin, and runs verification inside an isolated guest `/tmp` directory.
- Toolchains and `.olean` caches live outside the repository under `${ANNEAL_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/agentflow-anneal}`.

## Class B Disable & Unship (`ADR-0002 §2.3`)

- Disable at runtime / local gate skip: `AFDESK_B_OFF=1 bash tools/check-anneal.sh`
- **Unship Trigger:** Remove `design/anneal/`, `tools/check-anneal.sh`, and the `google/anneal` bullet in `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` §2.3 in a single commit if either (a) `GlobalHoldGate` scalar rules are subsumed directly into the upstream `af` core CLI crate, or (b) another formal or model check guarantees the same invariants directly in CI (Class A `hold_gate_scalars.rs` itself stays in `af-desk-server`).
