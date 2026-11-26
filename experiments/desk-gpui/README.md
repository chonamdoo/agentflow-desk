# `desk-gpui` — AgentFlow Desk GPUI Workbench

Native Apple Silicon macOS Rust + GPUI client for AgentFlow Desk (`experiments/desk-gpui`).

## Build & Test

```bash
cargo test --manifest-path experiments/desk-gpui/Cargo.toml
cargo clippy --manifest-path experiments/desk-gpui/Cargo.toml --all-targets -- -D warnings
cargo build --release --manifest-path experiments/desk-gpui/Cargo.toml
```

## Launch

### Real Desk Launcher (Zero Flags)

With a local Desk server running (`AFDESK_HOME`, `CODEDEN_HOME`, `~/.agentflow-desk`, or `~/.codeden`):

```bash
sh experiments/desk-gpui/scripts/launch-real-desk.sh
```

Auto-discovery reads `server.json` + `install-token`, verifies `GET /api/health`, and defaults `--state-file` to `<home>/gpui-pty-bindings.json`. If no running server is found on interactive launch, the window displays a **Retry** banner.

### Unsigned Local macOS `.app` Bundle

Build `experiments/desk-gpui/dist/AgentFlow Desk GPUI.app`:

```bash
sh experiments/desk-gpui/scripts/bundle-macos-app.sh
open "experiments/desk-gpui/dist/AgentFlow Desk GPUI.app"
```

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
- `--home <PATH>`: explicit Desk home directory for auto-discovery.
- `--token <TOKEN>` or `DESK_TOKEN` env: bearer token override.
- `--diff-scope <session|uncommitted>`: initial diff scope.
- `--bench-report <JSON_PATH>`: write startup, thread, inbox, PTY, and diff timing JSON metrics.
- `--pty-marker <STR>`: marker substring tracked in PTY output (defaults to `AF_BENCH_MARKER_`).
- `--auto-quit-after-ms <MS>`: flush metrics and exit cleanly after `MS` milliseconds.

## Keyboard Shortcuts

- `Cmd+1`: Focus **Tasks** (`af.runs` & `sessions`, `Up`/`Down`/`Enter`, `+ New Session`)
- `Cmd+2`: Focus **Thread** (transcript + Korean-IME-safe composer: `Enter` send, `Shift+Enter` newline, `Cmd+V` paste)
- `Cmd+3`: Focus **Terminal** (multi-tab PTY + Korean IME + `Cmd+V` bracketed paste)
- `Cmd+4`: Focus **Diff** (virtualized file list & unified diff lines)
- `Cmd+5`: Focus **Inbox** (open approvals/notices, Approve/Deny/Dismiss, Jump to Session; `af:` items read-only)
- `Cmd+K`: Focus sidebar quick filter (Korean-IME-safe; `Esc` clears/blurs)
- `Cmd+Shift+T`: Toggle AgentFlow v2 **Dark / Light** theme across all panes and Terminal ANSI palette
- `Cmd+N`: Open **New Session** modal (`Enter` start, `Shift+Enter` newline, `Esc` cancel)
- `Cmd+W` / `Cmd+Q`: Close window / quit (detaches PTY sockets cleanly without killing runner PTYs)
