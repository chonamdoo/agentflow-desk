# PR Draft — `feat/agy-host-adapter-b2` (agy Stage-3 ACP Launcher · macOS Compatible · Host Parity Contract)

## Summary

Implements **P-b2** of the `agy` (Google Antigravity CLI) host adapter on top of merged P-b1 (`1e83d535`), adding the macOS-compatible stage-3 ACP launcher, `af-sandbox` HOME-exception profile & process-group quiescence supervision, shared closed-enum managed host abstraction, and single-loop parity guards across `claude`, `codex`, and `agy` — while keeping `AGY_SPAWN_ENABLED = false` and `REINJECT_ENABLED = false` intact.

### Design Doc First (`v2.10.36`)
- Updated `docs/design/agent-flow-v2-design.md` (`v2.10.36`, prepended before `v2.10.35`, zero unrelated line reflows):
  - **§8.1, §8.2, §31:** Lifted the Linux-only restriction on stage-3 `agy` ACP workers to support **macOS Seatbelt (`sandbox-exec` SBPL) + `af-sandbox::groups_macos` (`WorkerGroup` / `Termination` / `proc_signal_with_audittoken`)** alongside Linux Landlock ABI >= 6 + PID namespace subreaper; documented the exact macOS `dyld` requirement `(allow file-read-data (literal "/"))` while keeping `(allow ipc-posix-shm* ipc-posix-sem)` omitted and `(subpath "/")` forbidden.
  - **§8.2 Host Parity & Onboarding Contract:** Defined the 4 architectural guardrails (aligned with Desk ADR-0013):
    1. No God Trait — separate immutable descriptors (`ManagedLauncherSpec`, `Capabilities`) from transport behavior (`CliArgs` vs `AcpStdio`).
    2. Closed enum + static dispatch (`ManagedHost::{Claude, Codex, Agy}`, `ALL`, fail-fast `from_name`).
    3. Zero leaked `if host == Host::Agy` / string-match forks at call sites (`control.rs`, `managed.rs`, `hook.rs`, `main.rs`).
    4. Single-loop conformance tests across `claude`, `codex`, and `agy`.
  - **§33.15:** Permitted all live measurements M-1..M-18 (including M-11/M-12/M-13) to be executed and accepted on the owner's MacBook (macOS) in P-c.

### Implementation
1. **`af-sandbox` (`protect.rs`, `profile.rs`, `seatbelt.rs`, `supervise.rs`, `lib.rs`):**
   - Added `AgyHomeException` and `agy_managed_worker_profile()`: READ `~/.gemini`, default-deny WRITE strictly under validated subdirectories of `~/.gemini/antigravity-cli/`, write-deny `~/.gemini/config`, `~/.gemini/antigravity-cli/settings.json`, and peer host config dirs via `Profile.optional_deny_writes` + `protect::check_optional_roots`, strips `DBUS_SESSION_BUS_ADDRESS`.
   - Added `SpawnedPgrp`, `spawn_pgrp_piped`, `spawn_confined_pgrp_piped`, and cross-platform `terminate_pgrp_quiescent` (macOS `groups_macos::Termination` + child reap; Linux `-pgid` SIGTERM -> grace -> SIGKILL + reap + group probe).
2. **`af-host` (`agy_acp.rs`, `launcher.rs`, `decision.rs`, `lib.rs`):**
   - Added pure ACP v1 protocol builders/parsers (`initialize`, `session/new`, `session/prompt`, `session/cancel`, fail-closed `session/request_permission` with `allow_once`-only selection, 4 fixed launcher rejections, never `allow_always`, `ask_question` clean turn end, `authenticate`/trust refusal, `tool_call` secret drop via `af_core::secret::secret_shaped`, `usage` with `usd: None`), argv/env validators, and `ensure_spawn_enabled()`.
   - Added closed enum `ManagedHost::{Claude, Codex, Agy}` with `ALL`, fail-fast `from_name`, static-dispatch `descriptor()` (`ManagedLauncherSpec`), `enabled_managed_providers()`, and `is_enabled_managed_provider()`.
   - Added declarative `decision::fallback_output` and `decision::stop_output` so `af-cli` has zero `Host::Agy` forks.
3. **`af-cli` (`agy_launcher.rs`, `managed.rs`, `control.rs`, `hook.rs`, `main.rs`):**
   - Implemented safe-Rust (`#![forbid(unsafe_code)]`) `SessionDriver` in `agy_launcher.rs` with bounded line/total/stderr readers, wall-clock deadlines, two-rule boundary wiring via `af_boundary::judge::{judge_command, judge_paths}`, Seatbelt-confined spawn support, and `terminate_pgrp_quiescent` shutdown that never fabricates `quiescent: true` when a process survives.
   - Wired `ManagedHost` / `is_enabled_managed_provider` into `control.rs` and `managed.rs`, keeping `AGY_SPAWN_ENABLED = false` and `af start --provider agy` / `af run-tasks --provider agy` strictly rejected.
4. **Tests & Ledger (`tests/test_agy_host.py`, `docs/handoff/agy-host/LEDGER.md`):**
   - Added fake stdio ACP peer tests (including real macOS Seatbelt confinement + grandchild kill + SIGTERM-ignoring `quiescent == false` guard).
   - Added single-loop black-box parity test over `("claude", "codex", "agy")` covering §37 diagnostics (`af status --diagnostics`, run-row `hook_diagnostics`, `runtime.host_kind`), fail-open on malformed JSON, PreToolUse block diagnostics, read-only guarantee, session ID non-leakage, capabilities, and conformance C01–C24.

## Regression Ledger
- Matches `docs/handoff/agy-host/LEDGER.md` (all P-b1 and P-b2 guards implemented; zero weakened/skipped/xfailed tests; zero live `agy` or paid model calls; zero credential reads/moves).

## Build Gate & Safety Guarantees
- `af_host::agy::AGY_SPAWN_ENABLED == false`
- `af_host::agy::REINJECT_ENABLED == false`
- `af start --provider agy` and `af run-tasks --provider agy` rejected.
- `sh tools/lint-diff.sh origin/main...HEAD` passes with zero comments (`no-comments`), zero `.unwrap()`/`panic!()` in non-test code, and zero banned suppressions.
