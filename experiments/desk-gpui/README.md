# `desk-gpui` — AgentFlow Desk GPUI Workbench

Native Apple Silicon macOS Rust + GPUI client for AgentFlow Desk (`experiments/desk-gpui`).

## Build & Test

```bash
cargo test --manifest-path experiments/desk-gpui/Cargo.toml
cargo clippy --manifest-path experiments/desk-gpui/Cargo.toml --all-targets -- -D warnings
cargo build --release --manifest-path experiments/desk-gpui/Cargo.toml
```

## Launch

### Standalone Autostart & Real Desk Launcher (Zero Flags)

`desk-gpui` first checks for a running local Desk server (`AFDESK_HOME` or `~/.agentflow-desk`). If none is running and `--no-autostart` is not passed, it automatically launches the standalone Rust `af-desk-server` (`../Resources/bin/af-desk-server` inside the `.app` bundle, or `server-rs/target/{release,debug}/af-desk-server` in a dev checkout) with `--home`, `--port`, `--migrations-dir`, and `--web-dir`, and stops only the process it spawned when GPUI quits. Externally started servers are reused (`auto: <home>`) and left running on quit.

```bash
sh experiments/desk-gpui/scripts/launch-real-desk.sh
```

Auto-discovery reads `server.json` + `install-token`, verifies `GET /api/health`, and defaults `--state-file` to `<home>/gpui-pty-bindings.json`. If server discovery or startup fails on interactive launch, the window displays a **Retry** banner.

### Local macOS `.app` Bundle

Build a standalone `experiments/desk-gpui/dist/AgentFlow.app` (bundling `desk-gpui`, `Resources/bin/af-desk-server`, `Resources/drizzle`, `Resources/web` when available, and `Resources/bin/af` when available):

```bash
CODESIGN_IDENTITY=- sh experiments/desk-gpui/scripts/bundle-macos-app.sh
open "experiments/desk-gpui/dist/AgentFlow.app"
```

Signing is handled by `scripts/sign-macos-app.sh`, `scripts/codesign-identity.sh`, and `scripts/check-mac-signature.sh` with entitlements in `signing/AgentFlow.entitlements` and `signing/AgentFlowComputerUse.entitlements`. An explicit `CODESIGN_IDENTITY` wins (`-` forces ad-hoc even when `CSC_NAME` is exported). Otherwise `CSC_NAME` selects a macOS keychain Developer ID identity (`.p12` files and env vars are rejected fail-closed). Without either variable, `codesign-identity.sh` counts `Developer ID Application` identities in the keychain: one signs with hardened runtime, zero or several fall back to ad-hoc unless `SIGN_REQUIRE_DEVELOPER_ID=1` is set. Agents always pass `CODESIGN_IDENTITY=-`; real Developer ID signing and notarization via `scripts/release-mac.sh` are human-only steps documented in `docs/launch/macos-signing-and-notarization-runbook.md` (`design/SPEC/M5.md` §3). Signing, masking, entitlements, and release preflight are tested offline by `bash experiments/desk-gpui/scripts/test-codesign-identity.sh` and `CODESIGN_IDENTITY=- bash experiments/desk-gpui/scripts/test-macos-signing.sh`.

### Explicit Flags

```bash
./experiments/desk-gpui/target/release/desk-gpui \
  --url http://127.0.0.1:4317 \
  --token-file /path/to/install-token \
  --session-id <SESSION_ID> \
  --pty-id <PTY_ID> \
  --state-file /path/to/bindings.json \
  --diff-scope session
```

Additional flags:
- `--home <PATH>`: explicit Desk home directory for auto-discovery and standalone server startup.
- `--no-autostart`: disable standalone local Desk server autostart (only connect to an already-running server).
- `--server-entry <PATH>` or `AFDESK_SERVER_BIN` / `AFDESK_RUST_SERVER_BIN` env: explicit path to `af-desk-server` (or pass a `.js`/`.mjs` path via `--server-entry` / `AFDESK_SERVER_ENTRY` to use the legacy Node `cli.js` backend).
- `--node-bin <PATH>` or `AFDESK_NODE_BIN` env: explicit path to the Node.js binary when using a legacy `.js`/`.mjs` server entry.
- `--token <TOKEN>` or `DESK_TOKEN` env: bearer token override.
- `--diff-scope <session|uncommitted>`: initial diff scope.
- `--bench-report <JSON_PATH>`: write startup, thread, inbox, PTY, and diff timing JSON metrics.
- `--pty-marker <STR>`: marker substring tracked in PTY output (defaults to `AF_BENCH_MARKER_`).
- `--auto-quit-after-ms <MS>`: flush metrics and exit cleanly after `MS` milliseconds.

## Keyboard Shortcuts

- `Cmd+1`: Focus **Tasks** (project and session list, `Up`/`Down`/`Enter`)
- `Cmd+2`: Focus **Thread** (transcript + Korean-IME-safe composer: `Enter` send, `Shift+Enter` newline, `Cmd+V` paste)
- `Cmd+3`: Open **Home**
- `Cmd+4`: Focus **Diff** (virtualized file list & unified diff lines)
- `Cmd+5`: Open **Inbox** (open approvals and notices; `af:` items are read-only)
- `Cmd+6`: Open **Bots**
- `Cmd+K`: Open **global search** (`Esc` closes)
- `Cmd+P`: Pick a project
- `Cmd+Shift+P`: Pick the message recipient
- `Cmd+,`: Open **Settings**
- `Cmd+\`: Show or hide the sidebar
- `Cmd+Shift+T`: Toggle the dark or light theme
- `Cmd+Shift+W`: **Open Web UI** (opens the connected loopback Desk URL in the default browser)
- `Cmd+N`: Start a **new session**
- `Cmd+Shift+Up` / `Cmd+Shift+Down`: Select the previous or next project
- `Cmd+W` / `Cmd+Q`: Close window / quit (detaches PTY sockets cleanly and shuts down any GPUI-spawned standalone Desk server without touching external servers)
