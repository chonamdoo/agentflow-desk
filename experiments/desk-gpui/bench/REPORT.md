# Issue #139 Benchmark Report: Electron Desk (P0) vs Rust + GPUI Thin Client (P1)

**Generated:** 2026-11-26T11:39:36.474Z
**Host:** macOS 27.2.1 (26B131) · Apple M5 Pro (18 cores, 48 GB RAM)
**Clients Compared:**
- **P0 (Baseline):** Real `@codeden/desktop` (Electron 45.2.3) loading real built `@codeden/web` UI (`app/apps/desktop/dist`)
- **P1 (Prototype):** `experiments/desk-gpui/target/release/desk-gpui` (8.01 MB release binary)
- **Feature Subset:** Task/session list + Terminal PTY + Read-only Large Diff (embedded native browser / CDP excluded from both clients)

---

## 1. Executive Summary & #139 Go / No-Go Evaluation

**Verdict: CONDITIONAL GO (Proceed to P2 / Interactive macOS IME & VoiceOver Validation)**

- **Desktop Client Memory (`phys_footprint`, macOS `/usr/bin/footprint`):**
  - Active workspace (20-file / 5400-line diff + live terminal open): **1246.74 MB** (P0 Electron) → **192.92 MB** (P1 GPUI), a **-84.5%** change (**6.46x** reduction).
  - Active workspace RSS (`ps`): **1245.61 MB** (P0) → **106.71 MB** (P1), **-91.4%** (**11.67x** reduction).
- **Startup & Rendering Latency (10-run medians):**
  - Warm startup to task-list interactive: **446.3 ms** (P0) → **134.31 ms** (P1) (**-69.9%**, **3.32x** faster).
  - Large diff open (20 files, 5460 unified diff lines / +5400 lines): **1538.22 ms** (P0) → **303.36 ms** (P1) (**-80.3%**, **5.07x** faster).
  - Terminal first output: **911.67 ms** (P0) → **135.43 ms** (P1) (**-85.1%**).
- **Protocol & PTY Reattach Integrity:** Automated window-close & relaunch E2E test **PASSED** (GPUI PID 89890 killed → detached PTY emitted post-close marker → GPUI PID 89921 reattached via `--state-file` to identical `ptyId=bench-pty-fixed-01` and `runnerPtyPid=88397`, zero drops/dupes, negative invalid-`ptyId` respawn check passed).
- **Why Conditional:** Two macOS interactive checks cannot be completed in an unattended/non-TCC harness and remain **UNEXECUTED / MANUAL** (Section 7): real-Mac Korean Hangul IME candidate/preedit feel and VoiceOver screen-reader navigation.

---

## 2. Side-by-Side Comparison (P0 Electron vs P1 GPUI, n = 10 runs each)

> **macOS Memory Note:** All memory values are explicitly macOS metrics collected via `ps -axo rss=` (resident set size) and `/usr/bin/footprint -f bytes` (`phys_footprint`, Apple's primary dirty+compressed memory metric). `Desktop Client Total` excludes Desk `server.js` and `runner.js` processes, which are reported separately under Backend.

### 2.1 Startup & Interaction Latency (Medians across 10 runs)

| Metric | P0 Electron (Median) | P1 GPUI (Median) | Delta (P1 vs P0) | Notes |
| --- | ---: | ---: | ---: | --- |
| Cold startup → interactive (server stopped) | 678.32 ms | n/a (thin client) | — | P0 forks `server.js` + `runner.js`; P1 attaches to running server |
| Warm startup → window open | 268.81 ms | 81.74 ms | -69.6% (3.29x) | Server & runner already running |
| Warm startup → task-list interactive | 446.3 ms | 134.31 ms | -69.9% (3.32x) | Seeded `projects` + 6 `sessions` + `af.runs` |
| Window reopen / relaunch restore | 16.79 ms | 321.68 ms | +1815.9% | P0: hidden window `show()`; P1: full process relaunch + `--state-file` |
| Large diff open (20 files, 5,400+ lines) | 1538.22 ms | 303.36 ms | -80.3% (5.07x) | P0 warm tab switch: 834.14 ms |
| Terminal first output | 911.67 ms | 135.43 ms | -85.1% (6.73x) | P0 opens new tab PTY; P1 attaches to live runner PTY |
| Terminal input echo latency | 58.52 ms | 17.7 ms | -69.8% | See methodology note (§6): P0 DOM keystroke vs P1 `pty.input`→grid |

### 2.2 macOS Memory Split by Process Role (Active Workspace: Large Diff + Terminal Open)

| Process Role | P0 Electron RSS | P1 GPUI RSS | RSS Delta | P0 `phys_footprint` | P1 `phys_footprint` | `phys_footprint` Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **UI** (P0: Main + Renderer; P1: `desk-gpui`) | 1046.37 MB | 106.71 MB | -89.8% | 786.52 MB | 192.92 MB | -75.5% |
| └─ P0 Electron Main | — | — | — | 81.46 MB | n/a | — |
| └─ P0 Electron Renderer | — | — | — | 705.05 MB | n/a | — |
| **GPU** (P0: GPU Helper; P1: in-process Metal) | 94.28 MB | 0 MB (in-process) | — | 440.7 MB | 0 MB (in-process) | — |
| **Desktop Client Total** (UI + GPU + Utility/Other) | **1245.61 MB** | **106.71 MB** | **-91.4%** | **1246.74 MB** | **192.92 MB** | **-84.5%** |
| Backend: Desk `server.js` | 181.78 MB | 163.6 MB | -10% | 90.77 MB | 73.93 MB | -18.6% |
| Backend: Desk `runner.js` | 154.86 MB | 150.6 MB | -2.8% | 78.48 MB | 73.56 MB | -6.3% |

### 2.3 P0 Electron Baseline Stages (Cold Idle vs Warm Idle vs Active Workspace)

| P0 Stage | UI `phys_footprint` | GPU `phys_footprint` | Desktop Client Total RSS | Desktop Client Total `phys_footprint` |
| --- | ---: | ---: | ---: | ---: |
| Cold Idle (server started by Electron) | 178.15 MB | 400.27 MB | 632.15 MB | 601.88 MB |
| Warm Idle (attached to running server) | 178.44 MB | 402.54 MB | 630.19 MB | 601.67 MB |
| Active Workspace (Large Diff + Terminal) | 786.52 MB | 440.7 MB | 1245.61 MB | 1246.74 MB |

### 2.4 Hide / Background Memory Dwell

- **P0 Electron automated hide dwell:** Measured exact dwell median **5001.22 ms** (~5.0 s; configured 5,000 ms across 10 runs).
  - Desktop Client RSS delta: **+0.56 MB**
  - Desktop Client `phys_footprint` delta: **-135.64 MB**
  - *Note:* Electron's `RendererLifecycleController` recycles hidden BrowserWindows after `DEFAULT_IDLE_RECYCLE_MS = 30 * 60_000` (30 minutes). This automated 5.0 s dwell captures immediate macOS page-compression/reclaim on `win.hide()` without waiting 30 minutes; it is **not** a 30-minute dwell test.
- **P1 GPUI automated dwell:** Measured exact dwell median **5000.53 ms** (~5.0 s; `osascript` System Events hide succeeded in 10/10 runs — OS app hide active).
  - Desktop Client RSS delta: **+0.14 MB**
  - Desktop Client `phys_footprint` delta: **-90.22 MB**

---

## 3. Distribution Details (Median / Min / P95 / Max)

### P0 Electron (10 runs)
- Cold startup → interactive: 678.32 ms (min 658.44, p95 725.28, max 725.28)
- Warm startup → interactive: 446.3 ms (min 438.2, p95 467.49, max 467.49)
- Session open: 1397.74 ms (min 1368.46, p95 1418.01, max 1418.01)
- Large diff open: 1538.22 ms (min 1506.06, p95 1558.31, max 1558.31)
- Terminal first output: 911.67 ms (min 906, p95 919.9, max 919.9)
- Terminal input echo: 58.52 ms (min 54.91, p95 79.45, max 79.45)
- Window reopen: 16.79 ms (min 13.65, p95 23.08, max 23.08)
- Active Desktop Client RSS: 1245.61 MB (min 1237.98, p95 1249.31, max 1249.31)
- Active Desktop Client `phys_footprint`: 1246.74 MB (min 1228.38, p95 1249.4, max 1249.4)

### P1 GPUI (10 runs)
- Warm startup → window open: 81.74 ms (min 77.9, p95 91.32, max 91.32)
- Warm startup → task-list ready: 134.31 ms (min 104.04, p95 144.72, max 144.72)
- PTY attached: 135.26 ms (min 105.02, p95 145.54, max 145.54)
- Terminal first output: 135.43 ms (min 105.15, p95 145.7, max 145.7)
- Terminal input echo (`pty.input`→grid): 17.7 ms (min 16.45, p95 19.19, max 19.19)
- Large diff open: 303.36 ms (min 296.27, p95 323.82, max 323.82)
- Relaunch restore (`--state-file`): 321.68 ms (min 310.67, p95 341.43, max 341.43)
- Active Desktop Client RSS: 106.71 MB (min 104.98, p95 107.16, max 107.16)
- Active Desktop Client `phys_footprint`: 192.92 MB (min 173.52, p95 193.41, max 193.41)

---

## 4. Automated Window-Close & Relaunch PTY Reattach E2E Verification

- **Status:** **PASS**
- **Fixed PTY:** `ptyId = "bench-pty-fixed-01"`, `runnerPtyPid = 88397`
- **Pre-close attach (GPUI PID 89890):** `pty_id=bench-pty-fixed-01`, `pty_pid=88397`, `pty_attached=true`, `pty_marker_seen=true` (`AF_BENCH_MARKER_38cbdd426e4c`).
- **Process termination:** GPUI PID 89890 terminated & confirmed dead (`ESRCH`: `true`).
- **Detached emission check:** Runner `pty.attach` while GPUI was dead confirmed `exited=false`, `pid=88397`. Emitted post-close marker `AF_BENCH_POST_CLOSE_bcd74b0ae387` into live PTY while detached.
- **Relaunch attach via `--state-file` only (GPUI PID 89921, no `--pty-id` flag):**
  - `pidChangedOnRelaunch=true` (89890 → 89921)
  - Post-close marker seen: `pty_id=bench-pty-fixed-01`, `pty_pid=88397`, `pty_attached=true`, `pty_marker_seen=true`
  - Pre-close marker preserved on reattach: `pty_marker_seen=true`
  - Runner scrollback output-line counts: pre-close output = **1**, post-close output = **1** (zero drops, zero duplicates, zero silent respawn).
- **Negative Test ("장치를 끄면 실패" — nonexistent `ptyId`):**
  - Passed: **true** (`pty_attached=null`, `pty_pid=null`, `runnerRejectedNonexistent=true`).

---

## 5. Automated Diff Parity Verification

- **Status:** **PASS**
- **Base SHA:** `0831d6263bd4676c1f5ce74db63f18effca68b8f`
- **Server API (`POST /api/sessions/bench-sess-01/diff`, `{ "kind": "session" }`):**
  - Files: **20** (`src/module-01.ts` .. `src/module-20.ts`)
  - Additions / Deletions: **+5400 / -0**
  - Unified patch body lines (`+`/`-`/context): **5460**
- **Electron `@codeden/web` DiffPanel:** Rendered **20** file cards (`src/module-01.ts` .. `src/module-20.ts`, header `20 files+5400−0`).
- **GPUI `DiffPane`:** Observed **20** files and **5460** virtualized unified diff lines across all 10 runs (exact 1:1 parity).

---

## 6. Methodology, Environment & Honest Caveats

1. **Same Seeded Fixture & Feature Subset:** Both P0 and P1 ran against the identical deterministic seeded git repo + worktree (20 modified TypeScript files, 5,400 added lines), identical SQLite schema (`agentflow.db` with 1 project + 6 sessions + checkpoint 0), isolated `af` projection stub (`AGENT_FLOW_STATE_ROOT` inside temp dir), and isolated Desk `server.js` + `runner.js` on `127.0.0.1` ephemeral ports. Neither client ran embedded native browser/CDP views.
2. **Cold vs Warm Scope:** `desk-gpui` is a pure thin client connecting to an already-running Desk server; therefore, P1 compares directly against P0 **Warm** startup. P0 **Cold** startup (where Electron forks `server.js` + `runner.js`) is reported separately as the P0 baseline.
3. **Terminal Input Echo Measurement Difference:** In Electron (P0), Playwright typed `echo AF_ECHO_...` into `.xterm-helper-textarea` and awaited `.xterm-rows` DOM update. Because macOS Accessibility keystroke injection is unavailable in headless/non-TCC CLI runs, P1 GPUI input echo was measured by sending `pty.input` to the runner while `desk-gpui` was attached over `/ws/pty` and timing until `desk-gpui` updated `alacritty_terminal`'s `visible_text()` and flushed `pty_marker_seen: true`. Both measure runner→WS→terminal-emulator-render round-trip, while P0 additionally includes local Chromium keyboard event dispatch.
4. **Hide Dwell Duration:** Automated hide dwell was **~5.0 s** per run (`5001.22 ms` median P0, `5000.53 ms` median P1) — never claimed as 30 minutes. Electron's `RendererLifecycleController` idle recycle triggers after 30 minutes (`DEFAULT_IDLE_RECYCLE_MS`).
5. **macOS TCC Permissions:** Screen Recording TCC permission for `screencapture` was not granted in this session (reported by `@gpui-ui`); `System Events` window-hiding succeeded in 10/10 P1 GPUI runs, and `desk-gpui` Metal window launch and rendering were verified via GPUI `window_open_ms` telemetry and `phys_footprint`/RSS measurements.
6. **Exact Start/End Measurement Points:**
   - **P0 Electron (`bench-electron.mjs`):** `performance.now()` starts right before Playwright `_electron.launch(...)` and stops when `firstWindow()` resolves (`warmFirstWindowMs`), `[data-project-id="bench-proj-01"] button[aria-expanded]` is visible (`warmInteractiveMs`), session click → all 20 `[data-file]` diff cards have `height > 20` (`largeDiffOpenMs`), Terminal tab click → `.xterm-rows` non-empty output (`terminalFirstOutputMs`), and `.xterm-helper-textarea` typing → `.xterm-rows` DOM match (`terminalInputEchoMs`).
   - **GPUI P1–P3 vs P4 (post-review parity):** Earlier P1–P3 runs started GPUI timing after initial HTTP discovery / `BenchTracker::new()` before frame commit. P4 post-review `desk-gpui` starts `BenchTracker::start_from(Instant::now(), ...)` at the first line of `main()` (including CLI parsing and connection/health discovery) and records `window_open_ms`, `task_list_ready_ms`, and `diff_loaded_ms` inside `window.on_next_frame(...)` after `cx.notify()` so GPUI reflects full startup + post-render frame commit parity. (`bench-gpui.mjs` additionally records outer wall-clock `wallToReadyMs` and `relaunchRestoreMs` from Node `spawn()`.)

---

## 7. Manual Real-Mac Verification Checklist (UNEXECUTED / MANUAL)

The following checks require an interactive human desktop session on macOS and were **not** executed by the automated harness:

- [ ] **Korean Hangul IME (Input Method Editor) Interactive Test:**
  - Launch `experiments/desk-gpui/target/release/desk-gpui` in a real macOS desktop session with macOS 2-beolsik Korean input source active.
  - Type Hangul syllables (e.g., `ㅎㅏㄴㄱㅡㄹ` → `한글`) in the terminal pane: verify preedit underline appears in `TerminalPane`, Backspace edits jamo cleanly without dropping/duplicating characters, Enter/arrow/mouse-click commits composition cleanly, and Cmd+V paste works during/after composition.
- [ ] **macOS VoiceOver Accessibility Audit:**
  - Enable VoiceOver (`Cmd+F5`) and navigate Task List, Terminal, and Diff panes; document current GPUI accessibility element/role exposure gaps before any P2 promotion.
- [ ] **30-Minute Electron Hide/Background Idle Recycle Protocol:**
  - Launch real `@codeden/desktop`, load a seeded workspace with large diff + terminal, close/hide window to tray, record `footprint` at `t = 0`, `t = 5m`, `t = 15m`, and `t = 31m` (after `DEFAULT_IDLE_RECYCLE_MS = 1,800,000 ms` fires `BrowserWindow.destroy()`), then click the tray icon to wake and verify route/session restoration and post-recycle `phys_footprint`.

---

## 8. P2 Daily-Driver Non-Regression Comparison (P0 Electron vs P1 GPUI vs P2 GPUI, n = 10 runs)

P2 adds zero-flag `AFDESK_HOME` auto-discovery, live `ThreadPane` transcript + `POST /api/sessions/:id/messages` composer + interrupt, and multi-tab PTY terminal bar (`+ New Terminal` / detach-only tab close). Binary size: **8.01 MB**.

| Metric | P0 Electron (Median) | P1 GPUI (Median) | P2 GPUI (Median) | P2 vs P1 | P2 vs P0 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Warm startup → window open | 268.81 ms | 81.74 ms | 91.51 ms | +12% | -66% |
| Warm startup → task-list interactive | 446.3 ms | 134.31 ms | 142.51 ms | +6.1% | -68.1% |
| Large diff open (20 files, 5,400+ lines) | 1538.22 ms | 303.36 ms | 331.21 ms | +9.2% | -78.5% |
| Terminal first output | 911.67 ms | 135.43 ms | 150.36 ms | +11% | -83.5% |
| Terminal input echo | 58.52 ms | 17.7 ms | 17.02 ms | -3.8% | -70.9% |
| Active Desktop Client RSS (`ps`) | 1245.61 MB | 106.71 MB | 107.64 MB | +0.9% | -91.4% |
| Active Desktop Client `phys_footprint` | 1246.74 MB | 192.92 MB | 196.58 MB | +1.9% | -84.2% |

### P2 Automated Daily-Driver E2E Checks (`bench-p2-e2e.mjs`)
- **Overall Status:** **PASS**
- **Zero-flag `AFDESK_HOME` Auto-Discovery:** `passed=true`, `auto_discovered=true`, `task_list_ready_ms=166.73`, `thread_item_count=2`, `diff_file_count=20`.
- **Thread Message Send & Reload (Server API Mutation + GPUI Initial-Load Verification, no GUI click):** `passed=true` (`POST /api/sessions/:id/messages` persisted `beforeItems=2` → `afterItems=7`, `turns=1` → `2`, then freshly launched GPUI loaded `thread_item_count=7`).
- **Zero-flag Window-Close & Relaunch PTY Reattach:** `passed=true` (PID 63670 killed → PID 63695 zero-flag relaunched via `gpui-pty-bindings.json` to `ptyId=bench-pty-fixed-01`, `runnerPtyPid=63666`, pre/post markers `1`/`1`, negative invalid-`ptyId` check `passed=true`).

---

## 9. P3 Daily-Driver Non-Regression Comparison (P0 Electron vs P1 GPUI vs P2 GPUI vs P3 GPUI, n = 10 runs)

P3 adds the live `InboxPane` (`Cmd+5`, approvals/questions/dismiss/resolve with `af:` read-only guard), `NewSessionModal` (`Cmd+N`, Korean IME composer + conflict resolution), Stop button, and the unsigned macOS `AgentFlow Desk GPUI.app` bundle + `launch-real-desk.sh`. Binary size: **8.01 MB**.

| Metric | P0 Electron (Median) | P1 GPUI (Median) | P2 GPUI (Median) | P3 GPUI (Median) | P3 vs P2 | P3 vs P0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Warm startup → window open | 268.81 ms | 81.74 ms | 91.51 ms | 123.08 ms | +34.5% | -54.2% |
| Warm startup → task-list interactive | 446.3 ms | 134.31 ms | 142.51 ms | 194.99 ms | +36.8% | -56.3% |
| Large diff open (20 files, 5,400+ lines) | 1538.22 ms | 303.36 ms | 331.21 ms | 463.98 ms | +40.1% | -69.8% |
| Terminal first output | 911.67 ms | 135.43 ms | 150.36 ms | 200.05 ms | +33% | -78.1% |
| Terminal input echo | 58.52 ms | 17.7 ms | 17.02 ms | 18.15 ms | +6.6% | -69% |
| Active Desktop Client RSS (`ps`) | 1245.61 MB | 106.71 MB | 107.64 MB | 110.64 MB | +2.8% | -91.1% |
| Active Desktop Client `phys_footprint` | 1246.74 MB | 192.92 MB | 196.58 MB | 198.51 MB | +1% | -84.1% |

### P3 Automated Daily-Driver E2E Checks (`bench-p3-e2e.mjs`)
- **Overall Status:** **PASS**
- **Zero-flag `AFDESK_HOME` + INBOX + PTY:** `passed=true`, `auto_discovered=true`, `inbox_open_count=2`, `thread_item_count=2`, `diff_file_count=20`, `pty_attached=true`.
- **New Session & Inbox Dismiss (Server API Mutation + GPUI Initial-Load Verification, no GUI button click):** `passed=true` (`POST /api/sessions` `sessions=6` → `7`, `POST /api/inbox/dismiss` `inbox=2` → `1`, then freshly launched GPUI loaded `inbox_open_count=1`).
- **PTY Reattach & Negative Invalid-`ptyId`:** `passed=true` (PID 65608 killed → PID 65678 zero-flag relaunched to `ptyId=bench-pty-fixed-01`, `runnerPtyPid=65537`, pre/post markers `1`/`1`, negative check `passed=true`).
- **macOS `.app` Bundle Smoke:** `passed=true` (`--help` exited 0, zero-flag `auto_discovered=true`, `inbox_open_count=1`, `diff_file_count=20`).

---

## 10. P4 AgentFlow v2 Design Sync Non-Regression Comparison (P0 Electron vs P1 vs P2 vs P3 vs P4 AgentFlow v2 GPUI, n = 10 runs)

P4 applies the AgentFlow v2 visual design system (Warm Charcoal Dark + Warm Stone Light themes, `Cmd+K` Korean-IME-safe quick filter, status badges with glyphs, card hierarchy fixes, and macOS `AppIcon.icns` bundle). Binary size: **8.01 MB**.

| Metric | P0 Electron | P1 GPUI | P2 GPUI | P3 GPUI | P4 v2 GPUI | P4 vs P3 | P4 vs P0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Warm startup → window open | 268.81 ms | 81.74 ms | 91.51 ms | 123.08 ms | 109.33 ms | -11.2% | -59.3% |
| Warm startup → task-list interactive | 446.3 ms | 134.31 ms | 142.51 ms | 194.99 ms | 189.23 ms | -3% | -57.6% |
| Large diff open (20 files, 5,400+ lines) | 1538.22 ms | 303.36 ms | 331.21 ms | 463.98 ms | 338.23 ms | -27.1% | -78% |
| Terminal first output | 911.67 ms | 135.43 ms | 150.36 ms | 200.05 ms | 147.21 ms | -26.4% | -83.9% |
| Terminal input echo | 58.52 ms | 17.7 ms | 17.02 ms | 18.15 ms | 18.03 ms | -0.7% | -69.2% |
| Active Desktop Client RSS (`ps`) | 1245.61 MB | 106.71 MB | 107.64 MB | 110.64 MB | 111.76 MB | +1% | -91% |
| Active Desktop Client `phys_footprint` | 1246.74 MB | 192.92 MB | 196.58 MB | 198.51 MB | 198.93 MB | +0.2% | -84% |

### P4 v2 Automated E2E Verification (`bench-p3-e2e.mjs`)
- **Overall Status:** **PASS**
- **Zero-flag `AFDESK_HOME` + INBOX + PTY:** `passed=true`, `auto_discovered=true`, `inbox_open_count=2`, `thread_item_count=2`, `diff_file_count=20`, `pty_attached=true`.
- **New Session & Inbox Dismiss (Server API Mutation + GPUI Initial-Load Verification, no GUI button click):** `passed=true` (`POST /api/sessions` `sessions=6` → `7`, `POST /api/inbox/dismiss` `inbox=2` → `1`, then freshly launched GPUI loaded `inbox_open_count=1`).
- **PTY Reattach & Negative Invalid-`ptyId`:** `passed=true` (PID 94697 killed → PID 94781 zero-flag relaunched to `ptyId=bench-pty-fixed-01`, `runnerPtyPid=94388`, pre/post markers `1`/`1`, negative check `passed=true`).
- **CLI `--help` Token Redaction (`DESK_TOKEN` hidden):** `passed=true` (`exitedZero=true`, `tokenRedacted=true`).
- **macOS `.app` Bundle Smoke:** `passed=true` (`--help` exited 0, `helpTokenRedacted=true`, zero-flag `auto_discovered=true`, `inbox_open_count=1`, `diff_file_count=20`).
