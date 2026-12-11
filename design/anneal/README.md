# Anneal Lean 4 Formal Verification (Class B Gate)

Local / opt-in Linux formal verification harness using [`google/anneal`](https://github.com/google/anneal) pinned at commit `05c55059cca9179c9baf5210f372acf58c834e87` with Lean `v4.35.0` and pinned Rust toolchain `2026-05-31` (`f8a08b688cbe60acc386ed1fbd1b7cbaaf5576b1`).

## Verified production kernels

Each request captures the listed Rust source files directly. Lean checks `BodyVerified` on every captured body and checks `Proof.verify` over every valid scalar input.

| Package | Production caller | Checked behavior |
| --- | --- | --- |
| `hold_gate_scalars` | `GlobalHoldGate` in `fleet_projector.rs` | Only newer, nonzero generations activate a hold. E-STOP observations preserve epoch order and the equal-epoch reapply rule. Pause release distinguishes inactive, cancel, stale epoch, and success. |
| `decision_grounding_scalars` | Decision grounding in `af-desk-server` | Line ranges, Markdown fences, file admission, and retained block and byte budgets. [Package details](decision_grounding_scalars/README.md) |
| `policy_scalars` | `stop_decision`, `provider_decision`, `effective_autonomy`, and `step_approval_decision` in `af-protocol/src/policy.rs` | A non-normal host, active E-STOP, or disabled provider denies access. Rejection prevents advancement. Reducing a parent or requested level or removing owner elevation preserves a denied authority threshold. |
| `swarm_provenance_scalars` | Slice claims and plan consumption in `af-desk-db/src/pm_swarm.rs`, turn authority in `effective_autonomy` | A changed 64-bit epoch withdraws approval. Dispatch requires an approved state, an inactive E-STOP, and matching epochs. Authority stays within the parent and requested ranks and has a non-owner ceiling of `Supervised`. |

The last two requests read `server-rs/crates/af-protocol/src/`. The policy request captures the production module root `scalars.rs` so its theorem covers both `policy_scalars.rs` and the authority calculation in `swarm_scalars.rs`. The swarm request captures `swarm_scalars.rs` alone. Both use the same Lean narrowing theorem in `shared/`.

The policy model numbers stop precedence P1, disabled providers P3, monotonicity P2, the non-owner ceiling P6, and rejection P7. `effective_policy` calls the stop check before the provider check. Each adapter fixes the unused gate inputs to their permissive values and maps a denial to its existing reason. The monotonicity theorem compares the exact ranks returned by the shared Rust calculation. SQLite state lookup, transaction ordering, and Rust enum adapters remain part of the Rust integration tests.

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

- Disable at runtime / local gate skip: `AFDESK_B_OFF=1 bash tools/check-anneal.sh`
- **Unship Trigger:** Remove `design/anneal/`, `tools/check-anneal.sh`, and the `google/anneal` bullet in `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` §2.3 in a single commit if either (a) `GlobalHoldGate` scalar rules are subsumed directly into the upstream `af` core CLI crate, or (b) another formal or model check guarantees the same invariants directly in CI (Class A `hold_gate_scalars.rs` itself stays in `af-desk-server`).
