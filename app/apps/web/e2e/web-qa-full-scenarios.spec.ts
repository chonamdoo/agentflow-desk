import { expect, type Locator, type Page, test } from "@playwright/test";

type Box = { x: number; y: number; width: number; height: number };

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function ensureProject(page: Page): Promise<string> {
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

const EXPECTED_OPTIONAL_STATUS_PATHS: ReadonlyArray<{ status: number; pattern: RegExp }> = [
  { status: 404, pattern: /^\/api\/updates$/ },
  { status: 404, pattern: /^\/api\/projects\/[^/]+\/vision$/ },
  { status: 404, pattern: /^\/api\/automations(\/upcoming)?$/ },
  { status: 409, pattern: /^\/api\/sessions\/[^/]+\/diff$/ },
];

const CHROMIUM_RESOURCE_STATUS_MESSAGES = new Set([
  "Failed to load resource: the server responded with a status of 404 (Not Found)",
  "Failed to load resource: the server responded with a status of 409 (Conflict)",
]);

function trackErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => {
    errors.push(`pageerror: ${err.message}`);
  });
  page.on("response", (res) => {
    const status = res.status();
    if (status < 400) return;
    const pathname = new URL(res.url()).pathname;
    if (
      EXPECTED_OPTIONAL_STATUS_PATHS.some(
        (rule) => rule.status === status && rule.pattern.test(pathname),
      )
    ) {
      return;
    }
    errors.push(`http.${status}: ${res.request().method()} ${pathname}`);
  });
  page.on("console", (msg) => {
    if (msg.type() !== "error") return;
    const text = msg.text();
    if (CHROMIUM_RESOURCE_STATUS_MESSAGES.has(text)) {
      return;
    }
    errors.push(`console.error: ${text}`);
  });
  return errors;
}

function overlapArea(a: Box, b: Box): number {
  const w = Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y);
  return w > 0 && h > 0 ? w * h : 0;
}

async function requireBox(locator: Locator, label: string): Promise<Box> {
  await expect(locator, `${label} should be visible`).toBeVisible();
  const box = await locator.boundingBox();
  expect(box, `${label} should have a boundingBox`).not.toBeNull();
  return box as Box;
}

async function installSyntheticIncidentsRoute(page: Page): Promise<void> {
  const sha64 = "a".repeat(64);
  const draft = {
    schema: 1,
    draft_id: "inc-e2e-001",
    fingerprint: `fp-v1:${sha64}`,
    aliases: [],
    contract_id: "desk_projection_parity",
    observation_point_id: "desk_surface_parity_check",
    reason_code: "desk_surface_mismatch",
    owner_repo: "desk" as const,
    status: "confirmed" as const,
    visibility: "shareable" as const,
    unique_occurrence_count: 1,
    versions: {
      "0.7.9": {
        first_seen_ts: "2026-11-25T00:00:00Z",
        last_seen_ts: "2026-11-25T00:00:00Z",
        unique_occurrences: 1,
        kit_version: "0.2.0",
        binary_sha256: sha64,
      },
    },
    occurrences: [
      {
        occurrence_id: "occ-e2e-1",
        source: "desk_observation",
        observed_repo: "desk",
        version: "0.7.9",
        kit_version: "0.2.0",
        binary_sha256: sha64,
        observed_at: "2026-11-25T00:00:00Z",
        run_alias: "run-e2e-1",
        approved: false,
      },
    ],
    sources: ["desk_observation"],
    linked_issue: null,
    body: JSON.stringify(
      {
        schema: "incident-draft-body/1",
        draft_id: "inc-e2e-001",
        contract_id: "desk_projection_parity",
        reason_code: "desk_surface_mismatch",
        owner_repo: "desk",
        unique_occurrence_count: 1,
      },
      null,
      2,
    ),
  };

  let tracking: Record<string, unknown> | null = null;

  await page.route("**/api/af/incidents**", async (route) => {
    const req = route.request();
    const url = new URL(req.url());
    if (req.method() === "GET" && url.pathname === "/api/af/incidents") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          schema: 1,
          drafts: [draft],
          privateDrafts: [],
          unobserved: [],
          envOnly: [],
          publishSupported: true,
          publishConfig: {
            schema: 1,
            enabled: false,
            unattended_updates_enabled: false,
            targets: {},
          },
          dispatchLedger: {
            schema: 1,
            records: [],
            dropped_count: 0,
            error_counts: {},
          },
          approvals: {},
          tracking: tracking ? { [draft.draft_id]: tracking } : {},
          diagnosticDrafts: [],
        }),
      });
      return;
    }
    if (req.method() === "POST" && url.pathname === "/api/af/incidents/tracking") {
      const payload = req.postDataJSON() as Record<string, unknown>;
      tracking = {
        draftId: draft.draft_id,
        assigned: Boolean(payload.assigned),
        assignedBy: payload.assigned ? "human" : null,
        assignedAt: payload.assigned ? "2026-11-25T00:05:00Z" : null,
        reproduction: payload.reproduction,
        fixVerification: payload.fixVerification,
        independentReview: payload.independentReview,
        pullRequest: payload.pullRequest,
        rollout: payload.rollout,
        coreTrack: payload.coreTrack ?? null,
        deskTrack: payload.deskTrack ?? null,
        lateOldKitReports: 0,
        lastReopenDecision: null,
        updatedAt: "2026-11-25T00:06:00Z",
      };
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(tracking),
      });
      return;
    }
    await route.continue();
  });
}

async function authenticateAndCompleteSetup(page: Page): Promise<void> {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
}

test("S-01: first-run setup checklist and full navigation across core routes", async ({ page }) => {
  const errors = trackErrors(page);
  await installSyntheticIncidentsRoute(page);

  await test.step("verify setup checklist and skip setup into orchestrator home", async () => {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    if (!page.url().endsWith("/setup")) {
      await page.goto(`${env("CODEDEN_E2E_URL")}/setup`);
    }
    const checklist = page.getByTestId("setup-checklist");
    await expect(checklist).toBeVisible();
    await expect(checklist.getByText("Checking…")).toHaveCount(0, { timeout: 60_000 });
    for (const id of ["claude", "codex", "agy", "gh", "git", "browser"]) {
      await expect(checklist.locator(`[data-check=${id}]`)).toBeVisible();
    }
    await expect(page.getByTestId("setup-optional-providers")).toBeVisible();
    await page.getByRole("button", { name: "Skip setup" }).click();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByText("What should we build?")).toBeVisible();
  });

  const routes: ReadonlyArray<{ path: string; verify: () => Promise<Locator> }> = [
    {
      path: "/",
      verify: async () => {
        const el = page.locator("main").first();
        await expect(page.getByLabel("Message", { exact: true })).toBeVisible();
        return el;
      },
    },
    {
      path: "/inbox",
      verify: async () => {
        const el = page.getByTestId("inbox-filter-bar");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/bots",
      verify: async () => {
        const el = page.getByTestId("bot-workspace");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/channels",
      verify: async () => {
        const el = page.getByTestId("channels-page");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/reports",
      verify: async () => {
        const el = page.getByTestId("reports-page");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/incidents",
      verify: async () => {
        const el = page.getByTestId("incidents-page");
        await expect(el).toBeVisible();
        await expect(page.getByTestId("incident-item-inc-e2e-001")).toBeVisible();
        return el;
      },
    },
    {
      path: "/think",
      verify: async () => {
        const el = page.getByTestId("think-studio-page");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/settings/general",
      verify: async () => {
        const heading = page.getByRole("heading", { name: "Settings" });
        await expect(heading).toBeVisible();
        await expect(page.getByText("Appearance")).toBeVisible();
        return page.locator("main").first();
      },
    },
  ];

  await test.step("navigate all 8 core routes with zero errors and positive layout boxes", async () => {
    for (const entry of routes) {
      await page.goto(`${env("CODEDEN_E2E_URL")}${entry.path}`);
      const target = await entry.verify();
      const box = await requireBox(target, entry.path);
      expect(box.height, `${entry.path} height`).toBeGreaterThan(0);
    }
    expect(errors).toEqual([]);
  });
});

test("S-02: left sidebar resize (220px, 268px, 360px) keeps zero overflow and zero overlap with afKit sub-row", async ({
  page,
}) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  const project = await ensureProject(page);

  await page.route("**/api/snapshot", async (route) => {
    const res = await route.fetch();
    const json = (await res.json()) as {
      projects: Array<{ id: string; path: string }>;
      af?: {
        hold: null;
        projects: Array<Record<string, unknown>>;
        cards: unknown[];
        runs: unknown[];
      };
    };
    const proj = json.projects.find((p) => p.id === project);
    const augmented = {
      ...json,
      af: {
        hold: null,
        cards: [],
        runs: [],
        projects: [
          {
            id: project,
            path: proj?.path ?? env("CODEDEN_E2E_REPO"),
            kit: {
              version: "2.0.0-alpha.2",
              digest: "sha256-e2e-kit",
              capabilities: ["run"],
              differs_from_machine: true,
            },
            cards: [],
            runs: [],
          },
        ],
      },
    };
    await route.fulfill({ response: res, json: augmented });
  });

  await page.evaluate(() => {
    localStorage.removeItem("codeden.layout");
  });
  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}`);

  const sidebar = page.locator("aside").first();
  const separator = page.getByRole("separator", { name: "Resize sidebar" });
  const scrollerViewport = sidebar
    .getByTestId("sidebar-projects")
    .locator("[data-slot=scroll-area-viewport]");
  const group = sidebar.locator(`[data-project-id="${project}"]`);
  const kitVersion = group.getByTestId("sidebar-af-kit-version");
  await expect(kitVersion).toBeVisible();

  const assertSidebarBounds = async (expectedWidth: number) => {
    const sidebarBox = await requireBox(sidebar, `sidebar@${expectedWidth}`);
    expect(Math.round(sidebarBox.width)).toBe(expectedWidth);
    const sidebarRight = sidebarBox.x + sidebarBox.width;

    const widths = await scrollerViewport.evaluate((el) => [el.scrollWidth, el.clientWidth]);
    expect(widths[0], `scrollWidth at ${expectedWidth}px`).toBeLessThanOrEqual(widths[1] ?? 0);

    const headBox = await requireBox(group.locator("> div").first(), "project header row");
    const subRowBox = await requireBox(kitVersion.locator("xpath=.."), "afKit sub-row");
    expect(
      overlapArea(headBox, subRowBox),
      `header overlaps afKit sub-row at ${expectedWidth}px`,
    ).toBe(0);
    expect(subRowBox.x + subRowBox.width).toBeLessThanOrEqual(sidebarRight + 1);

    const differsBox = await requireBox(
      group.getByTestId("sidebar-af-kit-differs"),
      "afKit differs",
    );
    const installBox = await requireBox(
      group.getByTestId("sidebar-af-kit-install"),
      "afKit install",
    );
    const versionBox = await requireBox(kitVersion, "afKit version");
    for (const [label, box] of [
      ["version", versionBox],
      ["differs", differsBox],
      ["install", installBox],
    ] as const) {
      expect(box.x + box.width, `${label} clipped at ${expectedWidth}px`).toBeLessThanOrEqual(
        sidebarRight + 1,
      );
    }
    expect(overlapArea(versionBox, differsBox)).toBe(0);
    expect(overlapArea(differsBox, installBox)).toBe(0);
  };

  await test.step("check default 268px width", async () => {
    await assertSidebarBounds(268);
  });

  const dragSidebarTo = async (targetWidth: number) => {
    const sepBox = await requireBox(separator, "sidebar resize handle");
    const currentWidth = (await requireBox(sidebar, "sidebar")).width;
    const startX = sepBox.x + sepBox.width / 2;
    const startY = sepBox.y + sepBox.height / 2;
    const delta = targetWidth - currentWidth;
    await page.mouse.move(startX, startY);
    await page.mouse.down();
    await page.mouse.move(startX + delta, startY, { steps: 6 });
    await page.mouse.up();
  };

  await test.step("resize to minimum 220px and verify zero overflow/overlap", async () => {
    await dragSidebarTo(220);
    await assertSidebarBounds(220);
  });

  await test.step("resize to wide 360px and verify zero overflow/overlap", async () => {
    await dragSidebarTo(360);
    await assertSidebarBounds(360);
  });

  expect(errors).toEqual([]);
});

test("S-03: Bot Platform full flow (pack install, routine toggle, L0->L2, direct run, reload persistence, E-Stop)", async ({
  page,
}) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`);

  const workspace = page.getByTestId("bot-workspace");

  await test.step("verify bot-workspace renders with positive height", async () => {
    const box = await requireBox(workspace, "bot-workspace");
    expect(box.height).toBeGreaterThan(0);
  });

  const installPack = async (packId: string, expectedName: string) => {
    const installBtn = page.getByTestId(`install-pack-btn-${packId}`);
    await installBtn.scrollIntoViewIfNeeded();
    await installBtn.click();
    const modal = page.getByTestId("bot-pack-installer-modal");
    await expect(modal).toBeVisible();
    await modal.getByRole("checkbox").check();
    await modal.getByRole("button", { name: "Confirm L0 Install" }).click();
    await expect(modal).toBeHidden();
    const thread = page.getByTestId("bot-thread-view");
    await expect(thread).toBeVisible();
    await expect(thread.getByRole("heading", { name: expectedName })).toBeVisible();
  };

  await test.step("install Coding Coordinator Bot and confirm auto-focus on bot-thread-view", async () => {
    await installPack("coding_coordinator", "Coding Coordinator Bot");
    await expect(page.getByTestId("bot-setup-guidance")).toBeVisible();
  });

  await test.step("install Research & Watch Bot and toggle its routine via routine-toggle-*", async () => {
    await installPack("research_watch", "Research & Watch Bot");
    const inspector = page.getByTestId("bot-inspector");
    await inspector.getByRole("tab", { name: "Routines" }).click();
    const routinesPanel = page.getByTestId("inspector-panel-routines");
    await expect(routinesPanel).toBeVisible();
    const toggleBtn = routinesPanel.locator('[data-testid^="routine-toggle-"]').first();
    await expect(toggleBtn).toBeVisible();
    await expect(toggleBtn).toHaveText("활성화");
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.url().includes("/routines/") &&
          res.request().method() === "PATCH" &&
          res.status() === 200,
      ),
      toggleBtn.click(),
    ]);
    await expect(toggleBtn).toHaveText("일시정지");
    await expect(routinesPanel.getByText("ok", { exact: true }).first()).toBeVisible();
  });

  await test.step("adjust autonomy slider from L0 to L2", async () => {
    const inspector = page.getByTestId("bot-inspector");
    await inspector.getByRole("tab", { name: "Permissions" }).click();
    const slider = inspector.getByLabel("Autonomy level");
    await expect(slider).toHaveValue("0");
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.request().method() === "PATCH" &&
          res.status() === 200,
      ),
      slider.fill("2"),
    ]);
    await expect(slider).toHaveValue("2");
    await expect(inspector.locator("label").getByText("L2 Bounded")).toBeVisible();
    await expect(page.getByTestId("bot-thread-view")).toContainText("L2 ·");
  });

  const promptText = `QA direct run ${Date.now()}`;

  await test.step("submit direct prompt via bot-run-form and verify run persistence across reload", async () => {
    const form = page.getByTestId("bot-run-form");
    await expect(form).toBeVisible();
    const input = page.getByTestId("bot-run-prompt-input");
    const submitBtn = page.getByTestId("bot-run-submit-btn");
    await input.fill(promptText);
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.url().endsWith("/runs") &&
          res.request().method() === "POST" &&
          res.ok(),
      ),
      submitBtn.click(),
    ]);

    const runsList = page.getByTestId("bot-runs-list");
    await expect(runsList).toContainText(promptText);

    await page.reload();
    await expect(page.getByTestId("bot-workspace")).toBeVisible();
    const botSidebarBtn = page
      .getByTestId("sidebar-group-bots")
      .getByRole("button", { name: /Research & Watch Bot/ })
      .first();
    await botSidebarBtn.click();
    await expect(page.getByTestId("bot-thread-view")).toContainText("L2 ·");
    await expect(page.getByTestId("bot-runs-list")).toContainText(promptText);
  });

  await test.step("engage and release E-Stop via estop-toggle-btn", async () => {
    const estopBtn = page.getByTestId("estop-toggle-btn");
    const statusBar = page.getByTestId("bots-status-bar");
    await estopBtn.click();
    await expect(statusBar).toContainText("E-STOP: ACTIVE");
    await expect(page.getByTestId("open-create-bot-btn")).toBeDisabled();
    await expect(page.getByTestId("bot-run-prompt-input")).toBeDisabled();

    await estopBtn.click();
    await expect(statusBar).toContainText("E-STOP: OFF");
    await expect(page.getByTestId("open-create-bot-btn")).toBeEnabled();
    await expect(page.getByTestId("bot-thread-view")).toContainText("paused");
    await expect(page.getByTestId("bot-run-prompt-input")).toBeDisabled();
    const resumeBtn = page.getByTestId("inspector-toggle-bot-state");
    await expect(resumeBtn).toHaveText("Resume Bot");
    await resumeBtn.click();
    await expect(page.getByTestId("bot-thread-view")).toContainText("idle");
    await expect(page.getByTestId("bot-run-prompt-input")).toBeEnabled();
  });

  expect(errors).toEqual([]);
});

test("S-04: custom bot creation, pause/resume, and archive lifecycle", async ({ page }) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`);

  const botName = `QA Custom Bot ${Date.now()}`;

  await test.step("create a custom bot via open-create-bot-btn", async () => {
    await page.getByTestId("open-create-bot-btn").click();
    const modal = page.getByTestId("bot-create-modal");
    await expect(modal).toBeVisible();
    await modal.getByLabel("Bot display name").fill(botName);
    await modal.getByLabel("Bot role").fill("Deterministic QA verification specialist");
    await modal.getByRole("button", { name: "Create Bot" }).click();
    await expect(modal).toBeHidden();
    await expect(
      page.getByTestId("bot-thread-view").getByRole("heading", { name: botName }),
    ).toBeVisible();
  });

  await test.step("pause and resume the custom bot via inspector-toggle-bot-state", async () => {
    const toggleBtn = page.getByTestId("inspector-toggle-bot-state");
    await expect(toggleBtn).toHaveText("Pause Bot");
    await toggleBtn.click();
    await expect(toggleBtn).toHaveText("Resume Bot");
    await expect(page.getByTestId("bot-thread-view")).toContainText("paused");
    await expect(page.getByTestId("bot-run-prompt-input")).toBeDisabled();

    await toggleBtn.click();
    await expect(toggleBtn).toHaveText("Pause Bot");
    await expect(page.getByTestId("bot-thread-view")).toContainText("idle");
    await expect(page.getByTestId("bot-run-prompt-input")).toBeEnabled();
  });

  await test.step("archive the custom bot via inspector-archive-bot and verify removal after reload", async () => {
    await page.getByTestId("inspector-archive-bot").click();
    await expect(
      page.getByTestId("sidebar-group-bots").getByRole("button", { name: new RegExp(botName) }),
    ).toHaveCount(0);
    await page.reload();
    await expect(
      page.getByTestId("sidebar-group-bots").getByRole("button", { name: new RegExp(botName) }),
    ).toHaveCount(0);
  });

  expect(errors).toEqual([]);
});

test("S-06: Channels tabs and Inbox filter pills render cleanly without console/page errors", async ({
  page,
}) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);

  await test.step("exercise all 4 tabs on /channels", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/channels`);
    await expect(page.getByTestId("channels-page")).toBeVisible();
    await page.getByTestId("channels-tab-connectors").click();
    await expect(page.getByTestId("channels-connectors-section")).toBeVisible();
    await expect(page.getByTestId("connector-card-telegram")).toBeVisible();
    await page.getByTestId("channels-tab-pairings").click();
    await expect(page.getByTestId("pairing-request-submit")).toBeVisible();
    await page.getByTestId("channels-tab-tickets").click();
    await expect(page.getByTestId("ticket-issue-submit")).toBeVisible();
    await page.getByTestId("channels-tab-inbound").click();
    await expect(page.getByTestId("channels-inbound-section")).toBeVisible();
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflow).toBeLessThanOrEqual(0);
  });

  await test.step("exercise all 4 filter pills on /inbox", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    const filterBar = page.getByTestId("inbox-filter-bar");
    await expect(filterBar).toBeVisible();
    for (const label of ["All", "Needs an answer", "Reviews", "Problems"]) {
      const btn = filterBar.getByRole("button", { name: new RegExp(`^${label}`) });
      await btn.click();
      await expect(btn).toHaveAttribute("aria-pressed", "true");
    }
  });

  expect(errors).toEqual([]);
});

test("S-07: autonomous self-issue registration, tracking resolution, and Fake-provider session resolution", async ({
  page,
}) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  await api(page, "PATCH", "/settings", {
    providers: { orchestrator: { provider: "fake" }, pm: { provider: "fake" } },
  });
  const project = await ensureProject(page);
  await installSyntheticIncidentsRoute(page);

  await test.step("register & verify synthetic incident lifecycle on /incidents", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/incidents`);
    const itemBtn = page.getByTestId("incident-item-inc-e2e-001");
    await expect(itemBtn).toBeVisible();
    await itemBtn.click();
    await expect(page.getByTestId("incident-external-status-badge")).toContainText(
      "외부 전송 꺼짐",
    );
    await expect(page.getByTestId("incident-shared-fields")).toContainText("contract_id");

    await page.getByTestId("incident-tab-tracking").click();
    const stage = page.getByTestId("incident-lifecycle-stage");
    await expect(stage).toHaveAttribute("data-stage", "reported");

    await page.getByTestId("incident-assign-btn").click();
    await expect(page.getByTestId("incident-assigned-status")).toContainText("사람 배정 완료");
    await expect(stage).toHaveAttribute("data-stage", "reported");

    const sha64 = "c".repeat(64);
    await page.getByTestId("incident-repro-status-select").selectOption("reproduced");
    await page.getByTestId("incident-repro-condition").fill("Fake E2E parity check");
    await page.getByTestId("incident-base-sha").fill("deadbeef");
    await page.getByTestId("incident-base-failed-test").fill("parity.test.ts");
    await page.getByTestId("incident-fix-sha").fill("cafebabe");
    await page.getByTestId("incident-same-test-passed").check();
    await page.getByTestId("incident-normal-control-passed").check();
    await page
      .getByTestId("incident-pr-url")
      .fill("https://github.com/codeden-e2e/demo-repo/pull/1");
    await page.getByTestId("incident-pr-author").fill("factory-builder");
    await page.getByTestId("incident-reviewer").fill("independent-qa");
    await page.getByTestId("incident-review-verdict").selectOption("approved");
    await page.getByTestId("incident-pr-merged").check();
    await page.getByTestId("incident-merge-sha").fill("abcdef12");
    await page.getByTestId("incident-rollout-build-version").fill("0.7.10");
    await page.getByTestId("incident-rollout-build-sha256").fill(sha64);
    await page.getByTestId("incident-rollout-provenance-verified").check();
    await page.getByTestId("incident-rollout-sample-id").fill("sample-e2e-1");
    await page.getByTestId("incident-rollout-observed-build-ref").fill(sha64);
    await page.getByTestId("incident-rollout-premise-observed").check();
    await page.getByTestId("incident-rollout-normal-confirmed").check();
    await page.getByTestId("incident-save-tracking-btn").click();

    await expect(stage).toHaveAttribute("data-stage", "rollout_verified");
  });

  await test.step("resolve issue work on CODEDEN_E2E_REPO with Fake provider session", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}/new`);
    const draft = page.getByTestId("new-session");
    await expect(draft).toBeVisible();
    await expect(draft.getByRole("button", { name: "Provider and model" })).toContainText(/Fake/);
    const resolutionPrompt = "Resolve synthetic incident inc-e2e-001 on demo-repo";
    await draft.getByLabel("Message", { exact: true }).fill(resolutionPrompt);
    await draft.getByLabel("Message", { exact: true }).press("Enter");
    await expect(page).toHaveURL(/\/sessions\/([^/?]+)/);
    const sessionId = page.url().match(/\/sessions\/([^/?]+)/)?.[1] ?? "";
    expect(sessionId.length).toBeGreaterThan(0);

    await expect(page.getByText(`Echo: ${resolutionPrompt}`)).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole("button", { name: "Stop", exact: true })).toHaveCount(0, {
      timeout: 30_000,
    });
    await expect(page.getByRole("button", { name: "Add tests" })).toBeVisible();
    expect(errors).toEqual([]);
    await page.goto(`${env("CODEDEN_E2E_URL")}/`);
    await api(page, "POST", `/sessions/${sessionId}/stop`, {});
  });
});

test("S-08: multi-viewport layout (1440x900, 1024x768, 390x844), Ctrl/Cmd+K palette, and dark/light theme toggle", async ({
  browser,
}) => {
  const modKey = process.platform === "darwin" ? "Meta" : "Control";

  await test.step("1440x900 desktop: Command Palette navigation and dark/light theme toggle", async () => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const errors = trackErrors(page);
    try {
      await authenticateAndCompleteSetup(page);
      await page.goto(`${env("CODEDEN_E2E_URL")}/`);

      const initialDark = await page.evaluate(() =>
        document.documentElement.classList.contains("dark"),
      );
      expect(initialDark).toBe(true);

      await page.keyboard.press(`${modKey}+k`);
      const palette = page.getByRole("dialog", { name: "Command palette" });
      await expect(palette).toBeVisible();
      const input = palette.getByPlaceholder(
        "Search sessions, transcripts, projects, bots and actions…",
      );
      await input.fill("Bots");
      await page.keyboard.press("Enter");
      await expect(palette).toBeHidden();
      await expect(page).toHaveURL(/\/bots$/);

      await page.keyboard.press(`${modKey}+k`);
      await expect(palette).toBeVisible();
      await input.fill("Toggle light");
      await palette.getByRole("option", { name: /Toggle light \/ dark theme/ }).click();
      await expect
        .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
        .toBe(false);

      await page.getByRole("button", { name: "Dark theme" }).click();
      await expect
        .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
        .toBe(true);

      expect(errors).toEqual([]);
    } finally {
      await context.close();
    }
  });

  await test.step("1024x768 narrow desktop: zero horizontal overflow and zero sidebar/main overlap", async () => {
    const context = await browser.newContext({ viewport: { width: 1024, height: 768 } });
    const page = await context.newPage();
    const errors = trackErrors(page);
    try {
      await authenticateAndCompleteSetup(page);
      for (const path of ["/", "/bots"]) {
        await page.goto(`${env("CODEDEN_E2E_URL")}${path}`);
        const sidebarBox = await requireBox(page.locator("aside").first(), `sidebar@${path}`);
        const mainBox = await requireBox(page.locator("main").first(), `main@${path}`);
        expect(overlapArea(sidebarBox, mainBox), `sidebar/main overlap on ${path}`).toBe(0);
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - window.innerWidth,
        );
        expect(overflow, `horizontal overflow on ${path}`).toBeLessThanOrEqual(0);
      }
      expect(errors).toEqual([]);
    } finally {
      await context.close();
    }
  });

  await test.step("390x844 mobile drawer navigation and zero horizontal overflow", async () => {
    const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      isMobile: true,
      hasTouch: true,
    });
    const page = await context.newPage();
    const errors = trackErrors(page);
    try {
      await authenticateAndCompleteSetup(page);
      await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
      await page.getByTestId("mobile-nav-button").tap();
      const drawer = page.getByTestId("mobile-nav");
      await expect(drawer).toBeVisible();
      await drawer.getByRole("link", { name: /^Bots$/ }).tap();
      await expect(drawer).toBeHidden();
      await expect(page).toHaveURL(/\/bots$/);
      await expect(page.getByTestId("bot-workspace")).toBeVisible();
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      );
      expect(overflow, "mobile /bots horizontal overflow").toBeLessThanOrEqual(0);
      expect(errors).toEqual([]);
    } finally {
      await context.close();
    }
  });
});
