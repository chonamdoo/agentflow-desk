# AgentFlow Web QA Scenario Matrix (`web-qa`)

This document defines the UI element/action inventory and executable QA scenario matrix for AgentFlow Desk (`@codeden/web` + `@codeden/server`) following the `web-qa` Scenario Record Contract.

## 1. Scope, Authorization, and Environment Boundaries

- **Target Surface**: AgentFlow Desk Web UI served by `@codeden/server` over an isolated local E2E server (`CODEDEN_E2E_URL`, `CODEDEN_E2E_LAUNCH_URL`, `CODEDEN_E2E_TOKEN`, `CODEDEN_E2E_REPO`).
- **Isolation & Safety Rules**:
  - Zero paid LLM calls (`provider: "fake"` only, `AGENTS.md` §3).
  - Zero real GitHub issue/PR mutations or CI runs (`CODEDEN_E2E_REPO` isolated local repository; synthetic incident fixture for `/incidents` UI).
  - Single-core `af` state boundaries respected (`af-stub.mjs` or isolated E2E API; no ledger edits).
- **Target Execution Matrix**:
  - **In-Scope Required Targets**:
    - `chromium-desktop-1440x900`: Playwright Desktop Chromium (`1440x900`) against live `@codeden/server` + runner.
    - `chromium-desktop-1024x768`: Playwright Desktop Chromium (`1024x768`) narrow desktop layout check.
    - `chromium-mobile-390x844`: Playwright Chromium mobile emulation (`390x844`, `isMobile: true`, `hasTouch: true`).
    - `server-vitest-integration`: Server Vitest integration suites (`orchestrator-bots-e2e.test.ts`, `factory-flow.test.ts`, `bots.test.ts`).
  - **Out-of-Scope / Excluded Targets** (not executed in this Playwright Chromium gate; recorded separately per `web-qa` execution contract):
    - `chrome-branded`, `macos-safari`, `ios-simulator-safari`, `android-emulator-chrome` (`OUT_OF_SCOPE` for this headless Chromium E2E gate; requires dedicated WebDriver/Appium device pass).
    - `explorer` (`EXCLUDED_UNAVAILABLE`: legacy Windows IE environment unavailable on macOS).

## 2. UI Element & Action Inventory

| ID | Route / Surface | Role / Element | Locator / Test ID | Supported User Actions | State / Visibility Conditions |
|---|---|---|---|---|---|
| `UI-SETUP-01` | `/setup` (`SetupPage`) | Setup checklist container | `[data-testid="setup-checklist"]`, `[data-check="claude\|codex\|agy\|gh\|git\|browser"]`, `[data-testid="setup-optional-providers"]` | Wait for detection settle, click `Skip setup` | Visible on initial run or direct `/setup` visit |
| `UI-SHELL-01` | App Shell (`Sidebar`) | Left sidebar & resize separator | `aside`, `[data-testid="sidebar-projects"]`, `[role="separator"][aria-label="Resize sidebar"]` | Pointer drag resize (`220px` min–`420px` max, `268px` default) | Desktop inline sidebar (`>= 1024px` non-coarse) |
| `UI-SHELL-02` | App Shell (`ProjectGroup`) | Project header & `afKit` sub-row | `[data-project-id]`, `[data-testid="sidebar-af-kit-version"]`, `[data-testid="sidebar-af-kit-differs"]`, `[data-testid="sidebar-af-kit-install"]` | Expand/collapse project, hover action links, install kit | `afKit` sub-row renders when `snapshot.af.projects` has kit info |
| `UI-SHELL-03` | App Shell (`CommandPalette`, `SidebarFooter`, `MobileNavDrawer`) | Palette dialog, theme toggle, mobile drawer | `Mod+K` (`Meta+k` macOS / `Control+k` Linux), `button[aria-label="Light theme"\|"Dark theme"]`, `[data-testid="mobile-nav-button"]`, `[data-testid="mobile-nav"]` | Keyboard open/search/navigate, theme toggle, mobile drawer open/close | Mobile nav button visible at `< 768px` or coarse `< 1024px` |
| `UI-ORCH-01` | `/` (`HomePage`) | Orchestrator empty state & composer | Heading `What should we build?`, `getByLabel("Message", { exact: true })`, `[data-testid="orchestrator-readonly-badge"]` | Type message, submit with `Enter`, expand `digest-disclosure` | Empty state shown until first orchestrator turn |
| `UI-INBOX-01` | `/inbox` (`InboxPage`) | Inbox header & filter bar | `[data-testid="inbox-filter-bar"]`, filter buttons `All`, `Needs an answer`, `Reviews`, `Problems` | Switch filter pills (`aria-pressed`), inspect items/empty state | Always rendered inside `/inbox` |
| `UI-BOTS-01` | `/bots` (`BotsPage`, `BotWorkspace`) | Workspace grid, E-Stop & create triggers | `[data-testid="bots-page"]`, `[data-testid="bot-workspace"]`, `[data-testid="bots-status-bar"]`, `[data-testid="open-create-bot-btn"]`, `[data-testid="estop-toggle-btn"]` | Inspect workspace bounds, open create modal, engage/release E-Stop | `open-create-bot-btn` disabled while E-Stop active |
| `UI-BOTS-02` | `/bots` (`BotPackGallery`, `BotPackInstallerModal`) | Scenario pack cards & L0 installer modal | `[data-testid="bot-pack-gallery"]`, `[data-testid="install-pack-btn-coding_coordinator"]`, `[data-testid="install-pack-btn-research_watch"]`, `[data-testid="bot-pack-installer-modal"]` | Click `Install Pack`, check L0 consent box, click `Confirm L0 Install` | Confirm disabled until L0 consent checkbox is checked |
| `UI-BOTS-03` | `/bots` (`BotWorkspace` main & inspector) | Bot thread, direct run form, runs list, inspector tabs | `[data-testid="bot-thread-view"]`, `[data-testid="bot-run-form"]`, `[data-testid="bot-run-prompt-input"]`, `[data-testid="bot-run-submit-btn"]`, `[data-testid="bot-runs-list"]`, `[data-testid^="routine-toggle-"]`, `getByLabel("Autonomy level")`, `[data-testid="inspector-toggle-bot-state"]`, `[data-testid="inspector-archive-bot"]` | Toggle routine paused/active, slide autonomy L0->L2, submit direct prompt, pause/resume/archive bot | Direct run disabled when E-Stop active or bot paused |
| `UI-BOTS-04` | `/bots` (`BotCreateModal`) | Custom bot creation dialog | `[data-testid="bot-create-modal"]`, `getByLabel("Bot display name")`, `getByLabel("Bot slug")`, `getByLabel("Bot role")`, button `Create Bot` | Fill form fields and submit to create custom bot | Submit enabled when name, valid slug, and role are present |
| `UI-CHAN-01` | `/channels` (`ChannelsPage`) | Channels header & 4 tabs | `[data-testid="channels-page"]`, `[data-testid="channels-tab-connectors\|pairings\|tickets\|inbound"]`, `[data-testid="channels-inbound-section"]` | Switch tabs, inspect connectors/pairings/tickets/webhooks | Renders 4 messenger providers and webhook status table |
| `UI-REP-01` | `/reports` (`ReportsPage`) | Usage and cost reports view | `[data-testid="reports-page"]`, heading `Usage and cost` | View usage totals, range picker, breakdowns | Always rendered inside `/reports` |
| `UI-INC-01` | `/incidents` (`IncidentsPage`, `AfIncidentDraftPanel`, `AfIncidentTrackingPanel`) | Incident list, draft panel, tracking panel | `[data-testid="incidents-page"]`, `[data-testid="incidents-shareable-list"]`, `[data-testid^="incident-item-"]`, `[data-testid="incident-tab-draft"]`, `[data-testid="incident-tab-tracking"]`, `[data-testid="incident-assign-btn"]`, `[data-testid="incident-lifecycle-stage"]`, `[data-testid="incident-save-tracking-btn"]` | Select draft, switch to tracking tab, assign confirmed defect, record repro/fix/review/rollout and save | External publish remains off by default (`incident-external-status-badge`) |
| `UI-THINK-01` | `/think` (`ThinkPage`) | Think / Ideas studio | `[data-testid="think-studio-page"]`, `[data-testid="everyday-prompt-input"]`, `[data-testid="everyday-start-button"]` | Select mode/lens, inspect composer | No repository required |
| `UI-SET-01` | `/settings/general` (`SettingsPage`) | General settings & Appearance | Heading `Settings`, section `Appearance` (`Dark`, `Light`, `System`) | Switch theme preference, inspect settings sections | Persists theme across views |
| `UI-PROJ-01` | `/projects/$projectId/new`, `/sessions/$sessionId` | New session draft & active transcript | `[data-testid="new-session"]`, `getByLabel("Message", { exact: true })`, transcript messages | Select Fake provider (default), submit prompt, observe `Echo:` reply and `idle` state | Requires registered project on `CODEDEN_E2E_REPO` |

## 3. User Scenario Matrix (Scenario Record Contract)

### S-01: First-Run Setup & Full Route Navigation
- **scenario_id**: `S-01`
- **requirement_source**: `design/SPEC/M1` (§14 setup checklist), Desk v2 route shell (`app/apps/web/src/router.tsx`)
- **page/state/element/action IDs**: `UI-SETUP-01`, `UI-ORCH-01`, `UI-INBOX-01`, `UI-BOTS-01`, `UI-CHAN-01`, `UI-REP-01`, `UI-INC-01`, `UI-THINK-01`, `UI-SET-01`
- **preconditions**: Fresh authenticated browser context on `CODEDEN_E2E_LAUNCH_URL`; isolated `/api/af/incidents*` route active for `/incidents` overview so `af-stub.mjs` does not emit HTTP 502.
- **data**: Isolated `E2eServer` session cookie and synthetic incident overview payload.
- **steps**:
  1. Navigate to `CODEDEN_E2E_LAUNCH_URL` (and `/setup` if setup was already completed by an earlier spec).
  2. Wait for `setup-checklist` primary tool checks (`claude`, `codex`, `agy`, `gh`, `git`, `browser`) and `setup-optional-providers` to finish checking.
  3. Click `Skip setup` and verify navigation to `/`.
  4. Navigate sequentially to `/`, `/inbox`, `/bots`, `/channels`, `/reports`, `/incidents`, `/think`, and `/settings/general`.
- **expected**:
  - `/setup` renders all 6 tool checks without hanging in `Checking…`.
  - `Skip setup` transitions to `/` (`What should we build?`).
  - All 8 routes render their primary container (`boundingBox().height > 0`), exhibit zero React error boundaries, and emit zero `console.error` or `pageerror` events.
- **oracle_source**: `APPROVED_CONTRACT` (`router.tsx` routes, `setup.tsx` checklist IDs) + `UI_STANDARD` (zero console/page errors, non-zero rendered bounds).
- **required_targets**: `chromium-desktop-1440x900`
- **cleanup**: Route interceptor removed on context close.
- **evidence**: Playwright assertions on checklist items, route URLs, root `boundingBox().height > 0`, and empty `console.error`/`pageerror` arrays.

### S-02: Left Sidebar Resize & `afKit` Sub-Row Layout Integrity
- **scenario_id**: `S-02`
- **requirement_source**: PR #131 (`fix/sidebar-resize-project-kit-layout`), `app/apps/web/src/stores/layout.ts` (`SIDEBAR.min=220`, `default=268`, `max=420`)
- **page/state/element/action IDs**: `UI-SHELL-01`, `UI-SHELL-02`
- **preconditions**: Project registered for `CODEDEN_E2E_REPO`; `/api/snapshot` augmented cleanly with `af.projects[].kit` (`version: "2.0.0-alpha.2"`, `differs_from_machine: true`).
- **data**: `CODEDEN_E2E_REPO` project; sidebar widths `268px` (default), `220px` (min), `360px` (wide).
- **steps**:
  1. Open `/projects/${projectId}` at default sidebar width (`268px`) and verify layout metrics.
  2. Pointer-drag `[role="separator"][aria-label="Resize sidebar"]` left to clamp at `220px` minimum and verify layout metrics.
  3. Pointer-drag `[role="separator"][aria-label="Resize sidebar"]` right to `360px` and verify layout metrics.
- **expected**:
  - At `220px`, `268px`, and `360px`: `[data-testid="sidebar-projects"] [data-slot=scroll-area-viewport]` satisfies `scrollWidth <= clientWidth` (zero horizontal overflow).
  - Project header row `boundingBox()` and `afKit` sub-row (`sidebar-af-kit-version`, `sidebar-af-kit-differs`, `sidebar-af-kit-install`) `boundingBox()` have zero overlap (`overlapArea === 0`) and remain within `sidebar.boundingBox().right + 1`.
- **oracle_source**: `APPROVED_CONTRACT` (`layout.ts` `SIDEBAR` constants, `project-group.tsx` flex-wrap sub-row) + `UI_STANDARD` (`scrollWidth <= clientWidth`, `overlapArea === 0`).
- **required_targets**: `chromium-desktop-1440x900`
- **cleanup**: Reset `codeden.layout` sidebar width or leave default on isolated context.
- **evidence**: Measured `boundingBox()` coordinates, `overlapArea === 0`, and `scrollWidth <= clientWidth` assertions at all 3 widths.

### S-03: Bot Platform Full User Flow (Pack Install, Routine Toggle, Autonomy L0->L2, Direct Run, Reload Persistence, E-Stop)
- **scenario_id**: `S-03`
- **requirement_source**: PR #132 (`bots-workspace-visibility-launch-ux`), `bot-backend` (`POST/GET /api/bots/:botId/runs`, `PATCH /api/bots/:botId/routines/:routineId`), `bot-ui` (`bot-run-*`, `routine-toggle-*`, `estop-toggle-btn`)
- **page/state/element/action IDs**: `UI-BOTS-01`, `UI-BOTS-02`, `UI-BOTS-03`
- **preconditions**: Navigate to `/bots` with `E-STOP: OFF`.
- **data**: Built-in scenario packs `coding_coordinator` (`Coding Coordinator Bot`) and `research_watch` (`Research & Watch Bot`, providing `daily_watch_brief` routine); prompt `"Summarize active workspace checks"`.
- **steps**:
  1. Verify `[data-testid="bot-workspace"]` has `boundingBox().height > 0`.
  2. Click `install-pack-btn-coding_coordinator`, confirm L0 install checkbox, click `Confirm L0 Install`, and verify auto-focus onto `bot-thread-view` showing `Coding Coordinator Bot`.
  3. Install `research_watch` pack (`install-pack-btn-research_watch`), verify auto-focus onto `bot-thread-view` showing `Research & Watch Bot`.
  4. Open Inspector `Routines` tab, verify `[data-testid^="routine-toggle-"]` toggles paused routine (`paused` -> `ok`, `활성화` -> `일시정지`).
  5. Open Inspector `Permissions` tab and adjust `Autonomy level` slider from `0` (`L0 Ask`) to `2` (`L2 Bounded`).
  6. Submit direct prompt `"Summarize active workspace checks"` via `bot-run-prompt-input` and `bot-run-submit-btn`.
  7. Verify run entry appears in `bot-runs-list`, reload the page (`page.reload()`), re-select the bot, and confirm run entry and `L2` autonomy persist.
  8. Click `estop-toggle-btn` to engage E-Stop, verify disabled controls, click `estop-toggle-btn` again to release E-Stop (fail-closed `paused` state; since #225 release works only for a `desktop_owner:` or `ssh_attach:` actor, which a loopback session with the install token cookie is, and any other session gets 403 `biometric_required`), and resume the bot via `inspector-toggle-bot-state` (`Resume Bot`).
- **expected**:
  - `bot-workspace` is visible with height > 0.
  - Scenario Pack installs at L0 and auto-focuses `bot-thread-view`.
  - Routine toggle persists via `PATCH /api/bots/:botId/routines/:routineId`.
  - Autonomy updates from `L0` to `L2` via `PATCH /api/bots/:botId`.
  - Direct run created via `POST /api/bots/:botId/runs` renders in `bot-runs-list` and survives full page reload via `GET /api/bots/:botId/runs`.
  - Engaging E-Stop marks `E-STOP: ACTIVE` and disables `open-create-bot-btn` & `bot-run-prompt-input`; releasing restores `E-STOP: OFF`, re-enables `open-create-bot-btn`, keeps previously estopped bots fail-closed `paused` (`bot-run-prompt-input` disabled) until `inspector-toggle-bot-state` (`Resume Bot`) restores `idle` and re-enables `bot-run-prompt-input`.
- **oracle_source**: `APPROVED_CONTRACT` (`bot-workspace.tsx`, `bots.tsx`, `bots.ts`, `builtin-packs.ts`) + `SPEC` (S-03 wave assignment).
- **required_targets**: `chromium-desktop-1440x900`
- **cleanup**: E-Stop released at end of scenario; installed test bots isolated to E2E `CODEDEN_HOME`.
- **evidence**: `boundingBox().height > 0`, API network/DOM state transitions, reload reread assertions, and zero console/page errors.

### S-04: Custom Bot Lifecycle (Create, Pause/Resume, Archive)
- **scenario_id**: `S-04`
- **requirement_source**: `app/apps/web/src/routes/bots.tsx`, `app/apps/web/src/components/bots/bot-create-modal.tsx`, `app/apps/web/src/components/bots/bot-workspace.tsx`
- **page/state/element/action IDs**: `UI-BOTS-01`, `UI-BOTS-03`, `UI-BOTS-04`
- **preconditions**: `/bots` loaded with E-Stop OFF.
- **data**: `displayName: "QA Custom Bot"`, `slug: "qa-custom-bot"`, `role: "Deterministic QA verification specialist"`.
- **steps**:
  1. Click `open-create-bot-btn` (`+ New Bot`) to open `bot-create-modal`.
  2. Fill Display Name and Role (auto-deriving slug `qa-custom-bot`) and click `Create Bot`.
  3. Confirm `bot-thread-view` displays `QA Custom Bot`.
  4. Click `inspector-toggle-bot-state` (`Pause Bot`) and verify `paused` state disables `bot-run-prompt-input`.
  5. Click `inspector-toggle-bot-state` (`Resume Bot`) and verify `idle` state re-enables `bot-run-prompt-input`.
  6. Click `inspector-archive-bot` (`Archive Bot`), reload page, and confirm `QA Custom Bot` no longer appears in `sidebar-group-bots`.
- **expected**:
  - Custom bot is created, selected, paused/resumed, and archived cleanly without leaving stale entries after reload.
- **oracle_source**: `APPROVED_CONTRACT` (`bot-create-modal.tsx`, `bot-workspace.tsx`, `bots.ts` `DELETE /api/bots/:botId`).
- **required_targets**: `chromium-desktop-1440x900`
- **cleanup**: Custom bot archived inside test flow.
- **evidence**: UI creation/pause/resume/archive assertions + reload absence check + zero console/page errors.

### S-05: Orchestrator Loaded-Bot Awareness & Routing (Named + Nameless Dispatch via Fake Provider)
- **scenario_id**: `S-05`
- **requirement_source**: `app/apps/server/test/orchestrator-bots-e2e.test.ts` (`bot-backend` wave), `app/apps/web/src/routes/home.tsx`
- **page/state/element/action IDs**: `UI-ORCH-01` (UI smoke), Server Integration (`orchestrator-bots-e2e.test.ts`)
- **preconditions**: Orchestrator role configured with Fake provider (`providers.orchestrator.provider = "fake"`), active bots loaded in `botStore`.
- **data**: Named bot dispatch prompt and nameless general coordination prompt.
- **steps**:
  1. Execute `pnpm --dir app --filter @codeden/server exec vitest run test/orchestrator-bots-e2e.test.ts` to verify server-level orchestrator status digest bot awareness, named bot dispatch, and nameless routing via Fake provider.
  2. In Playwright (`/`), verify the Orchestrator UI renders `orchestrator-readonly-badge` (`Read-only orchestrator`) and accepts a Fake-provider turn without console/page errors.
- **expected**:
  - Orchestrator status digest includes loaded active bots.
  - Named dispatch routes to the requested bot; nameless dispatch routes safely without paid LLM calls.
- **oracle_source**: `APPROVED_CONTRACT` (`orchestrator-bots-e2e.test.ts`, `orchestration.ts`, `home.tsx`).
- **required_targets**: `server-vitest-integration`, `chromium-desktop-1440x900`
- **cleanup**: Isolated temp server/DB teardown.
- **evidence**: `vitest run test/orchestrator-bots-e2e.test.ts` pass output + Playwright `/` orchestrator UI verification.

### S-06: Channels & Inbox View Checks + Zero Console/Page Errors
- **scenario_id**: `S-06`
- **requirement_source**: `app/apps/web/src/routes/channels.tsx`, `app/apps/web/src/routes/inbox.tsx`
- **page/state/element/action IDs**: `UI-CHAN-01`, `UI-INBOX-01`
- **preconditions**: Authenticated browser session against `E2eServer`.
- **data**: Built-in channel adapter status list and snapshot inbox state.
- **steps**:
  1. Navigate to `/channels` and verify `channels-page` header and meta strip.
  2. Click `channels-tab-connectors`, `channels-tab-pairings`, `channels-tab-tickets`, and `channels-tab-inbound` sequentially, verifying panel contents and `scrollWidth <= innerWidth`.
  3. Navigate to `/inbox`, verify `inbox-filter-bar`, and click each filter pill (`All`, `Needs an answer`, `Reviews`, `Problems`), verifying `aria-pressed="true"` transitions cleanly.
- **expected**:
  - All 4 Channels tabs and all 4 Inbox filters render cleanly with zero layout overflow and zero `console.error` / `pageerror` events.
- **oracle_source**: `APPROVED_CONTRACT` (`channels.tsx`, `inbox.tsx`) + `UI_STANDARD`.
- **required_targets**: `chromium-desktop-1440x900`
- **cleanup**: None (read-only navigation).
- **evidence**: Tab/filter state assertions, overflow check, and empty error log.

### S-07: Autonomous Self-Issue Registration & Resolution Journey
- **scenario_id**: `S-07`
- **requirement_source**: `app/apps/web/src/routes/incidents.tsx`, `app/apps/server/src/af/incidents.ts`, `app/apps/server/test/factory-flow.test.ts`
- **page/state/element/action IDs**: `UI-INC-01`, `UI-PROJ-01`
- **preconditions**: Isolated `CODEDEN_E2E_REPO` project registered; stateful isolated `/api/af/incidents*` route active for `/incidents` UI; Fake provider active for session execution.
- **data**: Synthetic shareable draft `inc-e2e-001` (`desk_projection_parity` / `desk_surface_mismatch`), synthetic SHA-256 (`"a".repeat(64)`), resolution prompt `"Resolve synthetic incident inc-e2e-001 on demo-repo"`.
- **steps**:
  1. Open `/incidents`, verify `incidents-policy-notice` (external publishing off by default), select `inc-e2e-001`, and verify `incident-shared-fields` and `incident-expected-result`.
  2. Switch to `incident-tab-tracking` (`B. 수정·배포 추적 (#180)`), click `incident-assign-btn` (`확인된 결함 배정`), and confirm `incident-assigned-status` updates to `사람 배정 완료 (human)` while `incident-lifecycle-stage` reports `reported`.
  3. Enter reproduction evidence, fix SHA verification, independent reviewer approval (`independent-qa` != `factory-builder`), PR merged flag, and matching rollout SHA-256 + sample ID, then click `incident-save-tracking-btn`.
  4. Verify lifecycle stage transitions to `배포 확인 완료` (`data-stage="rollout_verified"`).
  5. Navigate to `/projects/${projectId}/new`, verify Fake provider is active, submit `"Resolve synthetic incident inc-e2e-001 on demo-repo"`, verify transition to `/sessions/...`, `Echo:` reply from Fake provider, and clean idle completion (zero `Stop` button remaining).
- **expected**:
  - Synthetic incident moves cleanly through `reported` -> `rollout_verified` without enabling external GitHub publishing.
  - Fake-provider session on `CODEDEN_E2E_REPO` starts, streams `Echo:`, and resolves to `idle` with zero paid LLM calls and zero console/page errors.
  - Cross-referenced with `app/apps/server/test/factory-flow.test.ts` for full dark/software factory loop coverage using `FakeFactoryGithub`.
- **oracle_source**: `APPROVED_CONTRACT` (`incidents.tsx`, `af-incident-tracking-panel.tsx`, `new-session.tsx`) + `SPEC` (S-07 isolated resolution).
- **required_targets**: `chromium-desktop-1440x900`, `server-vitest-integration` (`factory-flow.test.ts`)
- **cleanup**: Stop any created E2E session via `/api/sessions/:id/stop`; unmount `/incidents` route interceptor.
- **evidence**: Lifecycle `data-stage` transitions, Fake session `Echo:` transcript & idle completion, and `factory-flow.test.ts` pass output.

### S-08: Multi-Viewport, Mobile Drawer & Keyboard Checks
- **scenario_id**: `S-08`
- **requirement_source**: `app/apps/web/src/lib/viewport.ts`, `app/apps/web/src/components/shell/command-palette.tsx`, `app/apps/web/src/stores/theme.ts`, `app/apps/web/src/lib/shortcuts.ts`
- **page/state/element/action IDs**: `UI-SHELL-01`, `UI-SHELL-03`, `UI-BOTS-01`, `UI-SET-01`
- **preconditions**: Authenticated browser contexts for `1440x900`, `1024x768`, and `390x844` (`isMobile: true, hasTouch: true`).
- **data**: Platform modifier (`Meta+k` on macOS, `Control+k` on Linux/Windows) for Command Palette.
- **steps**:
  1. At `1440x900` on `/`: press `Mod+K` (`Meta+k` on macOS / `Control+k` elsewhere) to open `Command palette` dialog, filter `"Bots"`, press `Enter`, and confirm navigation to `/bots`.
  2. Toggle theme from dark -> light -> dark via Command Palette `"Toggle light / dark theme"` (and verify `html.dark` class toggles off then on).
  3. At `1024x768`: verify `/` and `/bots` fit without horizontal page overflow (`scrollWidth <= innerWidth`) and sidebar does not overlap main content.
  4. At `390x844` (`isMobile: true, hasTouch: true`): visit `/inbox`, tap `mobile-nav-button` to open `mobile-nav` drawer, tap `Bots` link inside drawer, confirm drawer closes, `/bots` renders cleanly, and `scrollWidth <= innerWidth`.
- **expected**:
  - `Mod+K` opens Command Palette and routes cleanly via keyboard selection.
  - Theme toggles `dark` <-> `light` on `document.documentElement`.
  - All 3 viewports (`1440x900`, `1024x768`, `390x844`) have zero horizontal page overflow and zero console/page errors.
- **oracle_source**: `APPROVED_CONTRACT` (`shortcuts.ts`, `viewport.ts`, `command-palette.tsx`, `theme.ts`) + `UI_STANDARD`.
- **required_targets**: `chromium-desktop-1440x900`, `chromium-desktop-1024x768`, `chromium-mobile-390x844`
- **cleanup**: Close isolated viewport contexts and restore dark theme default.
- **evidence**: `documentElement.classList.contains("dark")` checks, `scrollWidth <= innerWidth` measurements across all 3 viewports, and zero console/page errors.

## 4. Gap Reconciliation Checklist

1. **Inventory ↔ Scenarios**: Every element group (`UI-SETUP-01` through `UI-PROJ-01`) maps to at least one scenario in `S-01`–`S-08`.
2. **Scenarios × Targets ↔ Execution**: Scoped Playwright Chromium execution (`S-01`–`S-04`, `S-06`–`S-08`) + Server Vitest integration (`S-05`, `S-07` factory) reconciled post-run; non-Chromium targets (`chrome-branded`, `macos-safari`, `ios-simulator-safari`, `android-emulator-chrome`, `explorer`) explicitly recorded as `OUT_OF_SCOPE` / `EXCLUDED_UNAVAILABLE`.
3. **Expected ↔ Evidence**: Every assertion in `app/apps/web/e2e/web-qa-full-scenarios.spec.ts` asserts positive UI/persistence state alongside zero `console.error` and zero `pageerror` invariants.
