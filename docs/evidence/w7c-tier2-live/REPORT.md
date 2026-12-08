# Wave 7-C Tier 2 Live Local CLI Verification Report (Refs #403)

- **Date (UTC):** `2026-12-08T04:32Z`–`2026-12-08T04:46Z`
- **Base Commit:** `origin/main@237009fd0f8828cf26b90dea95565982152794cb`
- **Branch:** `agy/w7c-2-tier2-live-evidence`
- **Acceptance Flag:** `AF_LIVE_CLI_ACCEPTANCE=1`
- **Safety & Isolation Controls:**
  - Stripped paid API keys and parent-session variables (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `GOOGLE_API_KEY`, `GOOGLE_APPLICATION_CREDENTIALS`, `GOOGLE_CLOUD_*`, `TYPESAFE_API_KEY`, `ANTIGRAVITY_*`, `CLAUDECODE`, `CODEX_THREAD_ID`, `AF_HOST_SESSION`) before every CLI and server run.
  - Executed inside isolated `/tmp/af-tier2-*` / `$TMPDIR/af-tier2-*` workspaces (`--port 0`, isolated `--data-dir`, `--lock-home`, `AGENT_FLOW_STATE_ROOT`).
  - Kept `AGY_USAGE_PROBE_ENABLED = false` (`server-rs/crates/af-desk-server/src/providers/agy_usage_probe.rs:20`) and `AGY_ACP_MODEL_DISCOVERY_ENABLED = false` (`server-rs/crates/af-desk-server/src/providers/agy_model_discovery.rs:23`) unmodified (`0` Rust/TS source changes).
  - Read `0` credential/token/auth files; scrubbed emails, bearer tokens, and home-directory prefixes from saved JSON artifacts.

---

## Summary Matrix

| Area | Check | Status | Measured Result / Blocker |
|---|---|---|---|
| **1A** | Local CLI availability (`claude`, `agy`, `codex`, `af`) | **PASS (availability) / PARTIAL (auth/quota)** | `claude 2.1.339` (`loggedIn: false`), `codex-cli 0.174.0` (`Logged in using ChatGPT`, usage limit hit), `agy 1.5.26` (active quota + ACP), `af 2.0.0-alpha.2` (`01a20f79-10f8-797d-ad76-08585d052d92`). |
| **1B** | Custom multi-provider workflow (`w7c-tier2-flow`) | **PASS** | `POST /api/af/compositions/check` (`200`, `ok: true`, `errors: []`, `fuelBound: 110`), `PUT /api/af/compositions/w7c-tier2-flow` (`200`), `POST /api/af/compositions/resolve-models` (`plan=claude`, `work=agy`, `review=codex`, `spec_check=claude` inherited). |
| **1C** | Live session + model switch (`agy`: `gemini-4-neon-medium` -> `gemini-4-carbon-medium`) | **PASS** | Turn 1 (`AGY_LIVE_T1_OK`, 6.6s) and Turn 2 (`AGY_LIVE_T2_SWITCH_OK`, 7.0s) completed with `error: null`. |
| **1D** | Todo (`work_items`) lifecycle & compaction | **PASS** | Create (`201`), `in_progress` (`200`), `verified_done` without `evidenceRef` rejected (`400 evidence_required_for_completion`), `verified_done` with `evidenceRef` (`200`), `dropped_by_user` (`200`), `compact` (`200`). |
| **1E** | A2UI (`genui`) + Playwright Chromium UI roundtrip | **PASS (UI + fail-closed gate)** | Toggle switch (`false` -> `true`), empty-submit regex validation error, valid `staging-eu` submit -> inline approval -> execute -> reload persistence (`0` `pageerror`s). Bot bound to `agy` (`read_only`) failed closed cleanly with `providers.agy_read_only`. |
| **1F** | Live Claude CLI sandbox smoke | **`[BLOCKED]`** | `[BLOCKED: Failed to authenticate: OAuth session expired and could not be refreshed]` (`returncode: 1`, `is_error: true`). |
| **2A** | `agy --version` & `agy usage --json` (15s timeout, 300s cache, `AFDESK_B_OFF=1`) | **PASS** | `agy 1.5.26 >= 1.5.22` (`85.5 ms`). `agy usage --json` succeeded twice (`5148.1 ms`, `3987.1 ms`, `< 15000 ms`) returning 4 rate-limit buckets; `agy_usage_probe` suite (`11/11`) verified 300s TTL caching and `AFDESK_B_OFF=1` suppression. |
| **2B** | Promptless `agy acp --stdio --process-per-session` (`0` `session/prompt`, `AFDESK_B_OFF=1`) | **PASS** | `initialize` (`protocolVersion: 1`) -> `session/new` -> `session/set_config_option` (`model=gemini-4-neon`) completed in `2784.4 ms` with `0` `session/prompt` calls, exposing 8 base models + 4 `thought_level` options (`low`, `medium`, `high`, `xhigh`); `agy_model_discovery` (`7/7`) + `AFDESK_B_OFF=1` server check verified `agy models` (20 suffixed entries) fallback. |
| **3A** | Claude `--resume` + `--append-system-prompt` prompt-cache consistency (`cache_read_input_tokens`) | **`[BLOCKED]`** | `[BLOCKED: Failed to authenticate: OAuth session expired and could not be refreshed]` across Turn 1, Turn 2 (`--resume`), and Turn 3 (`--resume`). |
| **3B** | Claude `probe_quota` & unsupported `--effort` fallback | **PARTIAL (`--effort` CLI warning observed; inference `[BLOCKED]`)** | `ClaudeAdapter::probe_quota` returns `None` (`claude.rs:1404-1413`). Passing `--effort ultra_invalid_tier2` to local `claude` emitted stderr warning `Warning: Unknown --effort value 'ultra_invalid_tier2' — ignoring it and using the default effort. Valid values: low, medium, high, xhigh, max.` before failing auth (`returncode: 1`). |
| **4A** | Codex Turn-2+ non-image attachment reachability under `codex exec resume` (no `--add-dir`) | **`[BLOCKED]` (inference) / Verified CLI grammar** | `codex exec resume --help` confirms `--add-dir` is absent on `exec resume`; Turn 1 created thread `01a253ed-5fdb-7d12-a675-13d541dc4b3b` and Turn 2 resumed it without `--add-dir`, then hit `[BLOCKED: You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at Dec 10th, 2026 10:00 PM.]`. |
| **4B** | Codex live `codex exec resume <missing-uuid>` vs `CODEX_SESSION_NOT_FOUND_SIGNATURES` | **PASS** | Exact stderr: `Error: thread/resume: thread/resume failed: no rollout found for thread id 01900000-0000-7000-8000-deadbeef0000 (code -32600)` (`returncode: 1`, `elapsed_ms: 648.6`), matching `"no rollout found for thread id"` in `CODEX_SESSION_NOT_FOUND_SIGNATURES`. |

---

## 1. Live Server, Custom Workflow, AGY Session, Work Items, A2UI & Sandbox Smoke

Evidence file: [`tier2-server-playwright-e2e.json`](tier2-server-playwright-e2e.json)

### 1.1 Setup Status & Model Refresh
- `GET /api/setup/status` (`200`):
  - `claude`: `installed: true`, `state: "missing"`, `loggedIn: false`, `version: "2.1.339"`
  - `codex`: `installed: true`, `state: "ok"`, `loggedIn: true`, `version: "0.174.0"`
  - `agy`: `installed: true`, `state: "unknown"`, `loggedIn: null`, `message: "세션 시작 시 확인"` (consistent with `AGY_USAGE_PROBE_ENABLED = false`)
- `POST /api/providers/{agy,codex,claude}/refresh-models` (`200`):
  - `agy`: `status: "live"`, `20` models via `agy models`
  - `codex`: `status: "live"`, `8` models via `codex app-server`
  - `claude`: `status: "live"`, `5` curated entries
- `AFDESK_B_OFF=1` server check:
  - Unauthenticated `GET /api/snapshot` returned `401` (Class A auth intact).
  - `GET /api/setup/status` returned `200`, `POST /api/providers/agy/refresh-models` returned `200` (`status: "live"`, `20` models from `agy models`).

### 1.2 Custom Multi-Provider Workflow (`w7c-tier2-flow`)
- In isolated `/tmp` repo initialized with `af install` (`AGENT_FLOW_STATE_ROOT` isolated, non-symlink `af` binary path `/Users/namdoo/.local/state/agent-flow/install/2.0.0-alpha.2-83802321/af`):
  - Note: pointing `tools.lock.json` at the `install/current` symlink failed fail-closed (`502 tools_lock_invalid`: parent `'current'` must not be a symlink), confirming symlink rejection works.
  - Using the concrete non-symlink binary path, `POST /api/af/compositions/check` ran live `af decl check composition` and returned `200` (`ok: true`, `errors: []`, `fuelBound: 110`).
  - `PUT /api/af/compositions/w7c-tier2-flow` returned `200`.
  - `PATCH /api/settings` + `POST /api/af/compositions/resolve-models` resolved: `plan -> claude (claude-sonnet-5-5, low)`, `work -> agy (gemini-4-neon-medium, medium)`, `review -> codex (gpt-5.4, high)`, `spec_check -> claude (inherited: true)`.

### 1.3 Live AGY Session, Model Switch, Work Items & Provider Error Classification
- Session `fdc37f34-4448-4899-998d-92d4d4e26724` (`provider: "agy"`, `model: "gemini-4-neon-medium"`):
  - Turn 1 completed with `AGY_LIVE_T1_OK` (`error: null`).
  - `PATCH /api/sessions/:id` switched model to `gemini-4-carbon-medium` (`200`).
  - Turn 2 completed with `AGY_LIVE_T2_SWITCH_OK` (`error: null`).
- Work items (`wi-1`, `wi-2`):
  - `PATCH` to `verified_done` without `evidenceRef` returned `400 evidence_required_for_completion`; with `evidenceRef: "tier2:agy:live-pass"` returned `200`; `wi-2` transitioned to `dropped_by_user`; `POST /api/sessions/:id/compact` returned `200` and preserved both items.
- Live error honesty in `af-desk-server`:
  - `claude` session failed with `code: "auth_required"` (`Failed to authenticate: OAuth session expired and could not be refreshed`).
  - `codex` session failed with `code: "usage_limit_reached"` (`You’ve hit your usage limit...`).

### 1.4 Playwright Screenshots (`app/apps/web/dist` served by live `af-desk-server`)
- [`01-live-agy-session.png`](screenshots/01-live-agy-session.png): Live AGY 2-turn conversation (`AGY_LIVE_T1_OK` -> `AGY_LIVE_T2_SWITCH_OK`) with model selector updated to `Gemini 4 Carbon (Medium)` and green WS `연결됨`.
- [`02-a2ui-validation-toggle.png`](screenshots/02-a2ui-validation-toggle.png): A2UI `toggle_group` switched `false -> true` and empty-submit regex validation error (`대상 환경은 영문 소문자·숫자·하이픈 3자 이상이어야 합니다.`).
- [`03-a2ui-live-agy-reloaded.png`](screenshots/03-a2ui-live-agy-reloaded.png): Valid `staging-eu` form submitted -> owner approval clicked -> `page.reload()` verified persisted user message, cleared form (`form_count_after_reload: 0`), and fail-closed `providers.agy_read_only` message for the `read_only` AGY bot.
- [`04-settings-providers.png`](screenshots/04-settings-providers.png): Settings -> Providers showing live detection (`Claude: Not signed in`, `Codex: 8 models · 7 capabilities · Ready`, `Antigravity: 20 models · 5 capabilities · Ready`).

### 1.5 Live Local Claude CLI Sandbox Smoke
- Executed `claude -p ... --settings <sandbox_settings> --tools Read --allowedTools Read(//<tmp_repo>/**)` with `sandbox.enabled=true`, `sandbox.failIfUnavailable=true`, `allowUnsandboxedCommands=false`, `autoAllowBashIfSandboxed=false`.
- **Result:** `[BLOCKED: Failed to authenticate: OAuth session expired and could not be refreshed]` (`returncode: 1`, `elapsed_ms: 823.6`). See [`claude-live-checks.json`](claude-live-checks.json).

---

## 2. `AGY_USAGE_PROBE_ENABLED` & `AGY_ACP_MODEL_DISCOVERY_ENABLED` Live Measurements

Evidence file: [`agy-probe-measurement.json`](agy-probe-measurement.json)

1. **`agy --version`:** `1.5.26` (`returncode: 0`, `85.5 ms`, satisfies `>= 1.5.22`).
2. **`agy usage --json`:**
   - Run 1: `returncode: 0`, `5148.1 ms` (`< 15000 ms` timeout).
   - Run 2: `returncode: 0`, `3987.1 ms` (`< 15000 ms` timeout; confirms `agy` CLI itself makes a ~4–5s network/RPC call each time, validating the server-side `AGY_USAGE_PROBE_CACHE_TTL = 300s` design).
   - Returned `"status": "SUCCESS"`, `"command": { "name": "usage", "data": { "groups": [...] } }` with 4 buckets (`gemini-weekly` 57%, `gemini-5h` 67%, `3p-weekly` 50%, `3p-5h` 100%) and zero personal/token fields.
3. **Promptless `agy acp --stdio --process-per-session`:**
   - `initialize` (`protocolVersion: 1`) -> `session/new` -> `session/set_config_option` (`configId: "model"`, `value: "gemini-4-neon"`) with **`0` `session/prompt` calls** completed in `2784.4 ms`.
   - `configOptions` returned `8` clean base models (`gemini-4-neon`, `gemini-4-carbon`, `gemini-4-hydrogen`, `gemini-pro-orchestrator-neon`, `gemini-pro-orchestrator`, `gemini-pro-orchestrator-argon`, `claude-opus-5-5`, `claude-sonnet-5-5`) + `thought_level` (`low`, `medium`, `high`, `xhigh`, default `high`) + `mode` (`default`, `accept-edits`, `auto`, `plan`).
   - By comparison, `agy models` returned `20` effort-suffixed entries (`gemini-4-neon-high`, `gemini-4-neon-xhigh`, etc.).
4. **Rust Suite Verification (`CARGO_TARGET_DIR=/tmp/af-swarm-target-w7c2`):**
   - `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test agy_usage_probe --test agy_model_discovery`: **`18 passed; 0 failed`** (`agy_usage_probe`: `11 passed`, `agy_model_discovery`: `7 passed`), verifying `AGY_USAGE_PROBE_ENABLED == false`, `AGY_ACP_MODEL_DISCOVERY_ENABLED == false`, 300s cache TTL, and `AFDESK_B_OFF=1` suppression.

---

## 3. Claude Live Checks

Evidence file: [`claude-live-checks.json`](claude-live-checks.json)

1. **`claude auth status`:** `{"loggedIn": false, "authMethod": "none", "apiProvider": "firstParty", ...}`.
2. **`--resume` + `--append-system-prompt` Prompt-Cache Consistency (`cache_read_input_tokens`):**
   - Turn 1 (`--append-system-prompt`), Turn 2 (`--resume <sid>` + same `--append-system-prompt`), and Turn 3 (`--resume <sid>` + same `--append-system-prompt`) all invoked session hooks (`SessionStart:startup` / `SessionStart:resume`) and persisted session ID `7395f225-aecf-4a7d-a369-d4aa92e6dfdd`, then failed prior to model inference with `[BLOCKED: Failed to authenticate: OAuth session expired and could not be refreshed]`.
   - `cache_read_input_tokens` was `0` (`model: "<synthetic>"`); live Anthropic prompt-cache hit consistency remains `[BLOCKED]` until local `claude login` is refreshed.
3. **`probe_quota` & Unsupported `--effort` Fallback:**
   - `ClaudeAdapter::probe_quota` (`server-rs/crates/af-desk-server/src/providers/claude.rs:1404-1413`) returns `None`.
   - Running `claude -p ... --effort ultra_invalid_tier2` emitted on stderr: `Warning: Unknown --effort value 'ultra_invalid_tier2' — ignoring it and using the default effort. Valid values: low, medium, high, xhigh, max.` before exiting `1` on OAuth expiry (demonstrating the CLI itself gracefully ignores unknown `--effort` values rather than failing arg parsing).

---

## 4. Codex Live Checks

Evidence file: [`codex-live-checks.json`](codex-live-checks.json)

1. **Missing-UUID Signature Check vs `CODEX_SESSION_NOT_FOUND_SIGNATURES`:**
   - Command: `codex exec resume 01900000-0000-7000-8000-deadbeef0000 --json --skip-git-repo-check --ignore-user-config --ignore-rules -c sandbox_mode="read-only" "Say ok"`
   - Exit code: `1` (`648.6 ms`), `stdout: ""`
   - Exact `stderr`: `Error: thread/resume: thread/resume failed: no rollout found for thread id 01900000-0000-7000-8000-deadbeef0000 (code -32600)`
   - **PASS:** Matches `"no rollout found for thread id"` in `CODEX_SESSION_NOT_FOUND_SIGNATURES` (`server-rs/crates/af-desk-server/src/providers/codex.rs:98`).
2. **Turn-2+ Non-Image Attachment Reachability under `codex exec resume` (no `--add-dir`):**
   - `codex exec resume --help` confirms `--add-dir` is not an accepted option on `exec resume`.
   - Turn 1 (`codex exec ... --add-dir <att_dir>`) started thread `01a253ed-5fdb-7d12-a675-13d541dc4b3b` and Turn 2 (`codex exec resume 01a253ed-5fdb-7d12-a675-13d541dc4b3b ...` without `--add-dir`) resumed the same thread ID, then both hit `[BLOCKED: You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase more credits or try again at Dec 10th, 2026 10:00 PM.]`.
   - Actual sandbox file-read reachability of a Turn-2+ non-image attachment remains `[BLOCKED]` until Codex quota resets.
