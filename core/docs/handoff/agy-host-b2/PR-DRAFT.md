# PR Draft — `feat/agy-host-adapter-b2` (agy Stage-3 ACP Launcher · macOS Compatible · Host Parity Contract · Pure-Rust Tests)

## Summary

Implements **P-b2** of the `agy` (Google Antigravity CLI) host adapter on top of merged P-b1 (`1e83d535`), adding the macOS-compatible stage-3 ACP launcher, `af-sandbox` HOME-exception profile & process-group quiescence supervision, closed-enum `ManagedHost` abstraction, and **100% pure-Rust integration tests** (`crates/af-cli/tests/agy_host.rs`, migrating all 26 guards from `tests/test_agy_host.py` and removing `tests/test_agy_host.py`) — while keeping `AGY_SPAWN_ENABLED = false` and `REINJECT_ENABLED = false` intact.

### Design Doc First (`v2.10.36`)
- Updated `docs/design/agent-flow-v2-design.md` (`v2.10.36`, prepended before `v2.10.35`, zero unrelated line reflows):
  - **§8.1, §8.2, §31:** Lifted the Linux-only restriction on stage-3 `agy` ACP workers to support **macOS Seatbelt (`sandbox-exec` SBPL) + `af-sandbox::groups_macos` (`WorkerGroup` / `Termination` / `proc_signal_with_audittoken`)** alongside Linux Landlock ABI >= 6 (with full Linux subreaper 결합 noted for production enablement); documented mandatory `protected_roots` (`check_roots`) vs optional host write-deny roots `optional_deny_writes` (`check_optional_roots`), canonical state-dir re-validation, and `(allow file-read-data (literal "/"))` for macOS `dyld` (while keeping `ipc-posix-shm*` omitted and `(subpath "/")` / `(allow file-read* (literal "/"))` forbidden).
  - **§8.2 Host Parity & Onboarding Contract:** Defined the 4 architectural guardrails (aligned with Desk ADR-0013):
    1. No God Trait — separate immutable descriptors (`ManagedLauncherSpec`, `Capabilities`) from transport behavior (`CliArgs` vs `AcpStdio`).
    2. Closed enum + static dispatch (`ManagedHost::{Claude, Codex, Agy}`, `ALL`, fail-fast `from_name`).
    3. Zero leaked `if host == Host::Agy` / `"claude" | "codex"` forks in `control.rs`, `managed.rs` entry dispatch, `hook.rs`, and `main.rs` (pre-existing Claude/Codex CLI execution internals in `managed.rs`/`review.rs` left untouched in P-b2).
    4. Single-loop pure-Rust conformance test across `ManagedHost::ALL` (`claude`, `codex`, `agy`).
  - **§33.15:** Permitted all live measurements M-1..M-18 (including M-11/M-12/M-13) to be executed and accepted on the owner's MacBook (macOS) in P-c.

### Implementation
1. **`af-sandbox` (`protect.rs`, `profile.rs`, `seatbelt.rs`, `supervise.rs`, `lib.rs`):**
   - Added `AgyHomeException`, canonical-returning `validate_agy_writable_state_dir`, `agy_managed_worker_profile()` (READ `~/.gemini`, default-deny WRITE strictly inside validated canonical `~/.gemini/antigravity-cli/` subdirs, write-deny `~/.gemini/config`, `settings.json`, and peer host config dirs via `optional_deny_writes` + `check_optional_roots`, strips `DBUS_SESSION_BUS_ADDRESS`).
   - Extracted DRY `prepare_checked_command` in `lib.rs`; `spawn_confined_pgrp_piped` merges validated `env_overrides` into the confined child.
   - Added `SpawnedPgrp` (with fail-fast `start_time` verification and fail-safe `Drop` `SIGKILL` to prevent leaked children/pgrps), `spawn_pgrp_piped`, and `terminate_pgrp_quiescent` (deadline-derived SIGKILL grace).
2. **`af-host` (`agy_acp.rs`, `launcher.rs`, `decision.rs`, `lib.rs`):**
   - Pure ACP v1 builders/parsers (`initialize` with `{fs:{false,false}, terminal:false}`, no `elicitation`, honest `clientInfo`; `session/new` `mcpServers:[]`; `session/prompt`; `session/cancel`; fail-closed `session/request_permission` with explicit `KNOWN_ACP_TOOLS` allowlist, zero `toolCall.title` fallback, strict JSON object `rawInput`, strict `BypassSandbox` / `Subagents` rejection on any non-false/non-null/malformed shape, `allow_once`-only selection, never `allow_always`, `ask_question` clean turn end; `sessionId` validation; auth/trust & unsupported client method refusal; `tool_call` secret drop via `secret_shaped`; `usage` with `usd: Option<f64> = None`), unified `build_acp_env` (with `GOOGLE_CLOUD_*` passthrough), and `ensure_spawn_enabled()`.
   - Closed enum `ManagedHost::{Claude, Codex, Agy}` with `ALL`, fail-fast `from_name`, static-dispatch `ManagedLauncherSpec` (accurate `SupportedBackends` per host, zero unused duplicate arrays), and declarative `decision::{fallback_output, stop_output}`.
3. **`af-cli` (`lib.rs`, `agy_launcher.rs`, `managed.rs`, `control.rs`, `hook.rs`, `main.rs`):**
   - Ships `af_cli::agy_launcher` (`#![forbid(unsafe_code)]`) with non-optional `AcpSandboxConfig` on production `launch_managed` (zero unconfined fallback), profile/session `cwd` equality check, validated ACP env merged *below* `profile.env` pins (so sandbox `TMPDIR`/`PATH`/`HOME` pins can never be overridden), deadline-honoring writer thread (zero stdin deadlock), drain-to-EOF stderr reader (zero SIGPIPE at 256 KiB), `secret_shaped` redaction on `ProtocolError`, strict `sessionId` enforcement (missing or mismatched `sessionId` fails closed), duplicate-key alias checks (`CommandLine`/`command` conflict rejected), and `AcpSessionOutcome::{may_record_worker_exited, exit_code}` so non-quiescent/failed runs never record `worker.exited` or return `rc 0`.
   - `managed.rs::launch()` checks `spec.spawn_enabled` first (fail-closed while `AGY_SPAWN_ENABLED = false`) and gates off `ManagedTransport::AcpStdio` with a clean fail-closed error until P-c measurements & full worktree-allocation wiring (zero placeholder stub).
4. **100% Pure-Rust Tests (`crates/af-cli/tests/agy_host.rs`, `crates/af-cli/src/agy_launcher.rs`):**
   - Migrated all 26 black-box guards from `tests/test_agy_host.py` into pure Rust `crates/af-cli/tests/agy_host.rs` (using `env!("CARGO_BIN_EXE_af")`, zero skips/weakening) and removed `tests/test_agy_host.py` (updating `tests/fixtures/host/conformance/catalog.json`, `tests/test_conformance.py` guard-path matcher, and `docs/handoff/agy-host/LEDGER.md`).
   - Expanded single-loop host parity test across `ManagedHost::ALL` (`claude`, `codex`, `agy`) covering §37 diagnostics (`af status --diagnostics`, run-row `hook_diagnostics`, `runtime.host_kind`), `HOST_CONFIG_NAMES` sandbox protection, fail-closed PreToolUse block, fail-open malformed JSON, Stop hook behavior, capabilities, and C01–C24.
   - Replaced all Python peer scripts in `agy_launcher.rs` tests with deterministic `/bin/sh` peers covering handshake, boundary, fail-closed adversarial permission shapes, secret redaction, `sessionId` mismatch, large stderr (>256 KiB), stalled stdin deadline, grandchild kill + `quiescent == false` `worker.exited` suppression, and real macOS Seatbelt confinement + child env checks.

## Regression Ledger
- Matches `docs/handoff/agy-host/LEDGER.md` (all P-b1 and P-b2 guards implemented in pure Rust; zero weakened/skipped/xfailed tests; zero live `agy` or paid model calls; zero credential reads/moves).

## Build Gate & Safety Guarantees
- `af_host::agy::AGY_SPAWN_ENABLED == false`
- `af_host::agy::REINJECT_ENABLED == false`
- `af start --provider agy` and `af run-tasks --provider agy` rejected.
- `sh tools/lint-diff.sh origin/main...HEAD` passes with zero comments (`no-comments`), zero `.unwrap()`/`panic!()` in non-test code, and zero banned suppressions.
