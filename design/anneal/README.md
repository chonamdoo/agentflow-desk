# Anneal Lean 4 Formal Verification (Class B Gate)

Local / opt-in Linux formal verification harness using [`google/anneal`](https://github.com/google/anneal) pinned at commit `05c55059cca9179c9baf5210f372acf58c834e87` with Lean `v4.35.0` and pinned Rust toolchain `2026-05-31` (`f8a08b688cbe60acc386ed1fbd1b7cbaaf5576b1`).

## Verified production kernels

Each request captures the listed Rust source files directly. Lean checks `BodyVerified` on every captured body and checks `Proof.verify` over every valid scalar input.

| Package | Production caller | Checked behavior |
| --- | --- | --- |
| `hold_gate_scalars` | `GlobalHoldGate` in `fleet_projector.rs` | Only newer, nonzero generations activate a hold. E-STOP observations preserve epoch order and the equal-epoch reapply rule. Pause release distinguishes inactive, cancel, stale epoch, and success. |
| `decision_grounding_scalars` | Decision grounding in `af-desk-server` | Line ranges, Markdown fences, file admission, and retained block and byte budgets. [Package details](decision_grounding_scalars/README.md) |
| `policy_scalars` | `stop_decision`, `provider_decision`, `effective_autonomy`, and `step_approval_decision` in `af-policy/src/lib.rs` | A non-normal host, E-STOP, scope pause, project pause, or disabled provider denies access. Rejection prevents advancement. Tightening any cap or removing attendance or owner authority cannot raise the effective rank. Blackbox execution caps it at `WorkspaceAuto`. |
| `swarm_provenance_scalars` | Slice transitions, claims, and plan consumption in `af-desk-db/src/pm_swarm.rs`, turn grants in `af-desk-server/src/policy_shadow.rs`, and parent authority in `effective_autonomy` | The transition gate accepts exactly seven edges. Dispatch requires approval, an inactive E-STOP, and a matching 64-bit epoch. A non-owner has at most `Supervised` authority. Queued and steered grants return the smaller authority rank in either order. |

The policy request captures `af-policy/src/scalars.rs` and its two Rust modules. Lean checks the returned execution ceiling as the input to the final rank calculation. The swarm request captures `swarm_scalars.rs` directly. Both requests use the Lean modules in `shared/`. Stage-4 batch decisions in `decide_pm_batch` compare epochs in the database transaction, outside the captured kernels.

The policy model numbers stop precedence P1, monotonicity P2, disabled providers P3, the non-owner ceiling P6, and rejection P7. `effective_policy` checks stops before providers. Stop reasons retain their priority in the Rust adapter. Non-owner grants share one authority rank. Equal ranks preserve the previous grant’s provenance label. Rust integration tests cover the enum adapters and SQLite transactions.

## Verification Policy & Scope

- **Current status:** `tools/check-anneal.sh` is a **local / opt-in Linux formal gate** (not yet wired into `.github/workflows/**` or `tools/check-adr-ci.sh` while GitHub Actions is paused and `.github/workflows/**` is frozen under `ADR-0029 §4`). PRs modifying a captured kernel, its proofs, or the gate must run `sh tools/check-anneal.sh --all` locally and attach the Receipt Schema v3 summary (enforced today as a manual review policy; once GitHub Actions resumes and `ADR-0029 §4` lifts, wire `tools/check-anneal.sh` into Linux CI).
- **Unstable feature flags & Stage-0 alpha caveats:** Verification passes `--allow-anneal-unstable capture_alpha,mir_ast,mir_semantics` to `cargo-anneal inspect`; Stage-0 receipts record `correspondence=inapplicable` (source-to-binary Pass 2 correspondence is decoupled) and `linux_landlock_seccomp` ExecSeal Tier 2 containment (shared host PID/mount metadata inside Linux).

## How to Run

```bash
sh tools/check-anneal.sh --all
```

A request path selects one package, for example `sh tools/check-anneal.sh design/anneal/policy_scalars/request.json`. With no arguments the gate checks `hold_gate_scalars`. Each package must pass receipt inspection and contain zero Lean `sorry` placeholders.

- On **Linux (`x86_64` / `aarch64`)**: verifies directly with `anneal-rustc-capture`, Lean `v4.35.0` inside `ExecSeal`, and `cargo-anneal inspect --require-untainted --require-crate-scope --require-containment --verify-artifacts --require-exact-artifacts --allowed-axioms propext,Quot.sound --allow-anneal-unstable capture_alpha,mir_ast,mir_semantics`.
- On **macOS (`arm64`)**: boots a `mounts: []` (zero host filesystem mounts, verified both via `limactl list` `Config.Mounts` and inside guest `mount`) Lima Linux `vz` VM (`af-anneal`) using a pinned Ubuntu 24.04 minimal cloud image digest, streams only `tools/check-anneal.sh`, the request, its listed Lean modules, and its declared Rust sources via `tar` over stdin, and runs verification inside an isolated guest `/tmp` directory.
- Toolchains and `.olean` caches live outside the repository under `${ANNEAL_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/agentflow-anneal}`.

The two server-side Rust files are `server-rs/crates/af-desk-server/src/orchestration/hold_gate_scalars.rs` and `server-rs/crates/af-desk-server/src/decision_grounding_scalars.rs`.

## Class B Disable & Unship (`ADR-0002 §2.3`)

A single-package run skips when Class B is disabled. The required gate `AFDESK_B_OFF=1 sh tools/check-anneal.sh --all` fails closed with exit 2.

| Class B boundary | Unship trigger |
| --- | --- |
| `design/anneal/hold_gate_scalars/` | Remove this package when the upstream core owns the hold rules or a CI proof covers the same generation, E-STOP, and release invariants. |
| `design/anneal/decision_grounding_scalars/` | Remove this package when the upstream core owns the grounding checks or a CI proof covers their range and budget invariants. |
| `design/anneal/policy_scalars/` | Remove this package when an upstream proof or CI model verifies the same production stop, provider, approval, and full autonomy-cap rules. |
| `design/anneal/swarm_provenance_scalars/` | Remove this package when an upstream proof or CI model verifies the same production epoch, dispatch, transition, parent-authority, and grant-narrowing rules. |
| `design/anneal/shared/` | Remove the shared Lean modules after the last request that imports them is retired or migrated. |

Retire `tools/check-anneal.sh` after the last package is removed. The production scalar kernels in `af-desk-server` and `af-policy` remain permanent Class A code.
