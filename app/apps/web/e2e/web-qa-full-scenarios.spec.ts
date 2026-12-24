import { expect, type Locator, type Page, test } from "@playwright/test";
import { proxyPageTraffic } from "./support/proxied-server";
import { openSidebarActions } from "./support/sidebar-actions";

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

async function authenticateAndCompleteSetup(page: Page): Promise<void> {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
}

const koQA = test.extend({ locale: "ko-KR" });

koQA("S-01: first-run setup checklist and full navigation across core routes", async ({ page }) => {
  const errors = trackErrors(page);

  await test.step("verify setup checklist and skip setup into orchestrator home", async () => {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    if (!page.url().endsWith("/setup")) {
      await page.goto(`${env("CODEDEN_E2E_URL")}/setup`);
    }
    const checklist = page.getByTestId("setup-checklist");
    await expect(checklist).toBeVisible();
    await expect(checklist.getByText(/확인 중…|Checking…/)).toHaveCount(0, { timeout: 60_000 });
    for (const id of ["claude", "codex", "agy", "gh", "git", "node"]) {
      await expect(checklist.locator(`[data-check=${id}]`)).toBeVisible();
    }
    await page.getByRole("button", { name: /설정 건너뛰기|Skip setup/ }).click();
    await expect(page).not.toHaveURL(/\/setup$/);
    await page.goto(`${env("CODEDEN_E2E_URL")}/home`);
    await expect(page.getByText("무엇을 도와드릴까요?")).toBeVisible();
  });

  const routes: ReadonlyArray<{ path: string; verify: () => Promise<Locator> }> = [
    {
      path: "/home",
      verify: async () => {
        const el = page.locator("main").first();
        await expect(page.getByLabel("메시지", { exact: true })).toBeVisible();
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
        await expect(page.getByTestId("incidents-policy-notice")).toBeVisible();
        await expect(page.getByText(/초안 \d+건 · 민감 \d+건/)).toBeVisible();
        await expect(page.getByTestId("incidents-shareable-list")).toBeVisible();
        await expect(el).not.toContainText("Invalid input");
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
        const heading = page.getByRole("heading", { name: "설정" });
        await expect(heading).toBeVisible();
        await expect(page.getByText("화면 표시")).toBeVisible();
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

test("S-02: left sidebar resize (220px, 272px, 360px) keeps zero overflow and zero overlap with child task rows", async ({
  page,
}) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  const project = await ensureProject(page);
  const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId: project,
    role: "agent",
    provider: "codex",
    purpose: `Sidebar resize check task ${Date.now()}`,
    workKey: `task:e2e-sidebar-resize-${Date.now()}`,
  });
  expect(started.status).toBe("started");

  try {
    await page.evaluate((id) => {
      const state = { expandedProjects: { [id]: true } };
      localStorage.setItem("codeden.layout", JSON.stringify({ state, version: 0 }));
    }, project);
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}`);

    const sidebar = page.locator("aside").first();
    const separator = page.getByRole("separator", { name: "Resize sidebar" });
    const scrollerViewport = sidebar
      .getByTestId("sidebar-projects")
      .locator("[data-slot=scroll-area-viewport]");
    const group = sidebar.locator(`[data-project-id="${project}"]`);
    const tasksContainer = group.getByTestId(`sidebar-project-tasks-${project}`);
    const taskRow = group.getByTestId(`sidebar-project-task-${started.sessionId}`);
    await expect(taskRow).toBeVisible();

    const assertSidebarBounds = async (expectedWidth: number) => {
      const sidebarBox = await requireBox(sidebar, `sidebar@${expectedWidth}`);
      expect(Math.round(sidebarBox.width)).toBe(expectedWidth);
      const sidebarRight = sidebarBox.x + sidebarBox.width;

      const widths = await scrollerViewport.evaluate((el) => [el.scrollWidth, el.clientWidth]);
      expect(widths[0], `scrollWidth at ${expectedWidth}px`).toBeLessThanOrEqual(widths[1] ?? 0);

      const headBox = await requireBox(group.locator("> div").first(), "project header row");
      const tasksBox = await requireBox(tasksContainer, "project child tasks container");
      const taskBox = await requireBox(taskRow, "project child task row");
      expect(
        overlapArea(headBox, tasksBox),
        `header overlaps child tasks at ${expectedWidth}px`,
      ).toBe(0);
      expect(headBox.x + headBox.width).toBeLessThanOrEqual(sidebarRight + 1);
      expect(tasksBox.x + tasksBox.width).toBeLessThanOrEqual(sidebarRight + 1);
      expect(taskBox.x + taskBox.width).toBeLessThanOrEqual(sidebarRight + 1);
    };

    await test.step("check the default sidebar at 1440px", async () => {
      await assertSidebarBounds(272);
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
  } finally {
    await api(page, "POST", `/sessions/${started.sessionId}/stop`, {}).catch(() => undefined);
    await api(page, "POST", `/sessions/${started.sessionId}/archive`, { force: false }).catch(
      () => undefined,
    );
  }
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
    await modal.getByRole("button", { name: "안전 모드로 추가" }).click();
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
    await page.getByTestId("toggle-inspector-btn").click();
    const inspector = page.getByTestId("bot-inspector");
    await expect(inspector).toBeVisible();
    const routinesDisclosure = inspector.getByTestId("inspector-disclosure-routines");
    await routinesDisclosure.locator("summary").click();
    const routinesPanel = page.getByTestId("inspector-panel-routines");
    await expect(routinesPanel).toBeVisible();
    const toggleBtn = routinesPanel.getByTestId(/^routine-toggle-(?:.+:)?daily_watch_brief$/);
    await expect(toggleBtn).toBeVisible();
    await expect(toggleBtn).toHaveText("다시 켜기");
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
    await expect(toggleBtn).toHaveText("멈춤");
    await expect(routinesPanel.getByText("활성", { exact: true }).first()).toBeVisible();
  });

  await test.step("adjust autonomy mode from L0 to L2", async () => {
    const inspector = page.getByTestId("bot-inspector");
    await inspector.getByRole("tab", { name: "확인 기준" }).click();
    const mode2Btn = inspector.getByTestId("autonomy-mode-btn-2");
    await expect(mode2Btn).toBeVisible();
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.request().method() === "PATCH" &&
          res.status() === 200,
      ),
      mode2Btn.click(),
    ]);
    await expect(mode2Btn).toContainText("선택됨");
    await expect(page.getByTestId("bot-thread-view")).toContainText("바로 실행 ·");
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
          (res.url().endsWith("/messages") || res.url().endsWith("/runs")) &&
          res.request().method() === "POST" &&
          res.ok(),
      ),
      submitBtn.click(),
    ]);

    const threadView = page.getByTestId("bot-thread-view");
    await expect(threadView).toContainText(promptText);
    await expect(threadView).toContainText("ok");

    await page.reload();
    await expect(page.getByTestId("bot-workspace")).toBeVisible();
    const botSidebarLink = page
      .getByTestId("sidebar-bots-section")
      .getByRole("link", { name: /Research & Watch Bot/ })
      .first();
    await botSidebarLink.click();
    await expect(page.getByTestId("bot-thread-view")).toContainText("바로 실행 ·");
    await expect(page.getByTestId("bot-thread-view")).toContainText(promptText);
  });

  await test.step("engage and release E-Stop via estop-toggle-btn", async () => {
    const estopBtn = page.getByTestId("estop-toggle-btn");
    const statusBar = page.getByTestId("bots-status-bar");
    const header = page.getByTestId("bots-page").locator("header").first();
    await expect(header.getByRole("heading", { level: 1 })).toHaveClass(/sr-only/);
    await expect(header.getByTestId("estop-toggle-btn")).toHaveCount(0);
    await expect(estopBtn).toBeHidden();
    const more = statusBar.getByLabel("운영 상태 더보기");
    await expect(more).toHaveAccessibleName("운영 상태 더보기");
    const content = page.getByTestId("bots-content-scroll");
    await content.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await expect.poll(() => content.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
    const expectSeparateRegions = async () => {
      const bar = await statusBar.boundingBox();
      const pane = await content.boundingBox();
      if (!bar || !pane) throw new Error("Missing bot page bounds");
      expect(pane.y).toBeGreaterThanOrEqual(bar.y + bar.height);
    };
    await expectSeparateRegions();
    await expect(more).toBeInViewport();
    await more.press("Enter");
    await expect(estopBtn).toHaveAccessibleName("전체 봇 멈춤");
    await expect(estopBtn).toBeVisible();
    await page.keyboard.press("Tab");
    await expect(estopBtn).toBeFocused();
    await estopBtn.press("Enter");
    await expect(statusBar).toContainText("전체 봇 멈춤 활성");
    await expect(estopBtn).toHaveAccessibleName("전체 봇 다시 켜기");
    await expect(estopBtn).toBeVisible();
    await expect(page.getByTestId("open-create-bot-btn")).toBeDisabled();
    await expect(page.getByTestId("bot-run-prompt-input")).toBeDisabled();

    await expectSeparateRegions();
    await expect(estopBtn).toBeFocused();
    await expect(estopBtn).toBeEnabled();
    await estopBtn.press("Enter");
    await expect(statusBar).toContainText("정상 동작 중");
    await expect(more).toBeFocused();
    await expect(estopBtn).toBeHidden();
    await expect(page.getByTestId("open-create-bot-btn")).toBeEnabled();
    await expect(page.getByTestId("bot-thread-view")).toContainText("대기");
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
    await page.getByTestId("toggle-inspector-btn").click();
    await expect(page.getByTestId("bot-inspector")).toBeVisible();
    const toggleBtn = page.getByTestId("inspector-toggle-bot-state");
    await expect(toggleBtn).toHaveText("이 봇 멈추기");
    await toggleBtn.click();
    const pauseDialog = page.getByTestId("bot-pause-dialog");
    await expect(pauseDialog).toContainText(botName);
    await pauseDialog.getByRole("button", { name: /^(취소|Cancel)$/ }).click();
    await expect(pauseDialog).toBeHidden();
    await expect(toggleBtn).toHaveText("이 봇 멈추기");
    await toggleBtn.click();
    await pauseDialog.getByTestId("bot-pause-confirm").click();
    await expect(toggleBtn).toHaveText("다시 켜기");
    await expect(page.getByTestId("bot-thread-view")).toContainText("멈춤");
    await expect(page.getByTestId("bot-run-prompt-input")).toHaveAttribute(
      "placeholder",
      /\/resume/,
    );

    await toggleBtn.click();
    await expect(toggleBtn).toHaveText("이 봇 멈추기");
    await expect(page.getByTestId("bot-thread-view")).toContainText("대기");
    await expect(page.getByTestId("bot-run-prompt-input")).toBeEnabled();
    await expect(page.getByTestId("bot-run-prompt-input")).not.toHaveAttribute(
      "placeholder",
      /\/resume/,
    );
  });

  await test.step("archive the custom bot via inspector-archive-bot and verify removal after reload", async () => {
    const [deleteRes] = await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.request().method() === "DELETE" &&
          res.status() === 200,
      ),
      page.getByTestId("inspector-archive-bot").click(),
    ]);
    const deleteJson = (await deleteRes.json()) as {
      ok?: boolean;
      bot?: { state?: string };
    };
    expect(deleteJson.ok).toBe(true);
    expect(deleteJson.bot?.state).toBe("archived");
    await expect(
      page.getByTestId("sidebar-bots-section").getByRole("link", { name: new RegExp(botName) }),
    ).toHaveCount(0);
    await page.reload();
    await expect(
      page.getByTestId("sidebar-bots-section").getByRole("link", { name: new RegExp(botName) }),
    ).toHaveCount(0);
  });

  expect(errors).toEqual([]);
});

koQA("S-06: Channels and Inbox filters have no console or page errors", async ({ page }) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);

  await test.step("exercise all 5 tabs on /channels", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/channels`);
    await expect(page.getByTestId("channels-page")).toBeVisible();
    await page.getByTestId("channels-tab-connectors").click();
    await expect(page.getByTestId("channels-connectors-section")).toBeVisible();
    await expect(page.getByTestId("connector-card-telegram")).toBeVisible();
    await expect(page.getByTestId("email-social-section")).toBeVisible();
    await expect(page.getByTestId("channels-open-wizard-btn")).toBeVisible();
    await page.getByTestId("channels-tab-pairings").click();
    await expect(page.getByTestId("pairing-request-submit")).toBeVisible();
    await page.getByTestId("channels-tab-tickets").click();
    await expect(page.getByTestId("ticket-issue-submit")).toBeVisible();
    await page.getByTestId("channels-tab-inbound").click();
    await expect(page.getByTestId("channels-inbound-section")).toBeVisible();
    const posts: string[] = [];
    page.on("request", (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === "POST" && path.startsWith("/api/channels/")) posts.push(path);
    });
    await page.getByTestId("inbound-test-sender").fill("unpaired-web-check");
    await page.getByTestId("inbound-test-text").fill("/board");
    await page.getByTestId("inbound-preview").click();
    await expect(page.getByTestId("inbound-preview-text")).toHaveText("/board");
    expect(posts).toEqual([]);
    await page.getByTestId("inbound-test-run-btn").click();
    await expect(page.getByTestId("inbound-test-verdict")).toHaveText(/^(차단|Blocked)$/);
    await page.getByTestId("inbound-test-provider").selectOption("email");
    await expect(page.getByTestId("inbound-test-result")).toHaveCount(0);
    await expect(page.getByTestId("inbound-test-run-btn")).toHaveCount(0);
    await page.getByTestId("inbound-open-email").click();
    await expect(page.getByTestId("catalog-email-from-input")).toBeFocused();
    expect(posts).toEqual(["/api/channels/inbound/test"]);
    await page.getByTestId("channels-tab-catalog").click();
    await expect(page.getByTestId("channels-catalog-section")).toBeVisible();
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflow).toBeLessThanOrEqual(0);
  });

  await test.step("exercise all 4 filter pills on /inbox", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    const filterBar = page.getByTestId("inbox-filter-bar");
    await expect(filterBar).toBeVisible();
    for (const label of ["전체", "응답 필요", "리뷰", "문제"]) {
      const btn = filterBar.getByRole("button", { name: new RegExp(`^${label}`) });
      await btn.click();
      await expect(btn).toHaveAttribute("aria-pressed", "true");
    }
  });

  expect(errors).toEqual([]);
});

koQA("S-07: incident contract and deterministic codex session", async ({ page }) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  await api(page, "PATCH", "/settings", {
    providers: {
      orchestrator: { provider: "codex", model: "gpt-5.4" },
      pm: { provider: "codex", model: "gpt-5.4" },
      agent: { provider: "codex", model: "gpt-5.4" },
    },
  });
  const project = await ensureProject(page);

  await test.step("verify real-server /incidents overview and tracking contract without route mocks", async () => {
    const overview = await api<Record<string, unknown>>(page, "GET", "/af/incidents");
    expect(Array.isArray(overview.drafts), "GET /af/incidents drafts must be an array").toBe(true);
    expect(
      Array.isArray(overview.privateDrafts),
      "GET /af/incidents privateDrafts must be an array",
    ).toBe(true);
    expect(typeof overview.publishSupported).toBe("boolean");
    expect(overview.tracking && typeof overview.tracking === "object").toBe(true);

    await page.goto(`${env("CODEDEN_E2E_URL")}/incidents`);
    const incidentsPage = page.getByTestId("incidents-page");
    await expect(incidentsPage).toBeVisible();
    await expect(page.getByText(/초안 \d+건 · 민감 \d+건/)).toBeVisible();
    await expect(page.getByTestId("incidents-shareable-list")).toBeVisible();
    await expect(incidentsPage).not.toContainText("Invalid input");
  });

  await test.step("resolve work on CODEDEN_E2E_REPO with real server codex session", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}/new`);
    const draft = page.getByTestId("new-session");
    await expect(draft).toBeVisible();
    await expect(
      draft.getByRole("button", { name: /^(제공자와 모델|Provider and model):/ }),
    ).toBeVisible();
    const resolutionPrompt = "Resolve synthetic incident inc-e2e-001 on demo-repo";
    await draft.getByLabel("메시지", { exact: true }).fill(resolutionPrompt);
    await draft.getByLabel("메시지", { exact: true }).press("Enter");
    await expect(page).toHaveURL(/\/sessions\/([^/?]+)/);
    const sessionId = page.url().match(/\/sessions\/([^/?]+)/)?.[1] ?? "";
    expect(sessionId.length).toBeGreaterThan(0);

    const threadBody = page.locator(
      'main [data-testid="first-message"], main [data-testid="transcript-scroll"]',
    );
    await expect(threadBody.getByText(resolutionPrompt)).toBeVisible({
      timeout: 30_000,
    });
    await expect(
      page.getByTestId("transcript-scroll").getByText("ok", { exact: true }),
    ).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByRole("button", { name: "답변 멈추기", exact: true })).toHaveCount(0, {
      timeout: 30_000,
    });
    expect(errors).toEqual([]);
    await page.goto(`${env("CODEDEN_E2E_URL")}/`);
    await api(page, "POST", `/sessions/${sessionId}/stop`, {});
  });
});

async function paletteModifier(page: Page) {
  return (await page.evaluate(() => {
    const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
    const candidate = nav.userAgentData?.platform || nav.platform || nav.userAgent || "";
    return /Mac|iPhone|iPad|iPod/i.test(candidate);
  }))
    ? "Meta"
    : "Control";
}

async function expectPaletteReady(page: Page) {
  const search = page.getByTestId("app-sidebar").getByRole("button", { name: "검색", exact: true });
  await expect(search).toBeVisible();
  await expect(search).toBeEnabled();
}

koQA(
  "S-08: home keyboard search becomes available after a delayed first snapshot",
  async ({ page }) => {
    await authenticateAndCompleteSetup(page);
    const hold = Promise.withResolvers<void>();
    const palette = page.getByRole("dialog", { name: "명령 팔레트" });
    const waiting = page.getByTestId("initial-connection");
    const { proxy, onPageRequest } = await proxyPageTraffic(env("CODEDEN_E2E_URL"));
    try {
      await page.goto(proxy.rewriteUrl(env("CODEDEN_E2E_LAUNCH_URL")));
      await expect(page.getByTestId("app-sidebar")).toBeVisible();
      onPageRequest("/api/snapshot", async () => {
        await hold.promise;
        return undefined;
      });
      await page.goto(`${proxy.url}/`);
      await expect(waiting).toBeVisible();
      await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
      await page.keyboard.press(`${await paletteModifier(page)}+k`);
      await expect(palette).toHaveCount(0);
      hold.resolve();
      await expectPaletteReady(page);
      await expect(waiting).toHaveCount(0);
      await expect(palette).toHaveCount(0);
      await page.keyboard.press(`${await paletteModifier(page)}+k`);
      await expect(palette).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(palette).toBeHidden();
    } finally {
      hold.resolve();
      await proxy.close();
    }
  },
);

test("S-08: multi-viewport layout (1440x900, 1024x768, 390x844), Ctrl/Cmd+K palette, and dark/light theme toggle", async ({
  browser,
}) => {
  await test.step("1440x900 desktop: Command Palette navigation and dark/light theme toggle", async () => {
    const context = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      locale: "ko-KR",
      colorScheme: "dark",
    });
    const page = await context.newPage();
    const errors = trackErrors(page);
    try {
      await authenticateAndCompleteSetup(page);
      await page.goto(`${env("CODEDEN_E2E_URL")}/`);

      await expectPaletteReady(page);
      const initialDark = await page.evaluate(() =>
        document.documentElement.classList.contains("dark"),
      );
      expect(initialDark).toBe(true);

      const modKey = await paletteModifier(page);
      await page.keyboard.press(`${modKey}+k`);
      const palette = page.getByRole("dialog", { name: "명령 팔레트" });
      await expect(palette).toBeVisible();
      const input = palette.getByPlaceholder("세션, 대화 기록, 프로젝트, 봇, 작업 검색…");
      await input.fill("bots workspace");
      await page.keyboard.press("Enter");
      await expect(palette).toBeHidden();
      await expect(page).toHaveURL(/\/bots$/);

      await page.keyboard.press(`${modKey}+k`);
      await expect(palette).toBeVisible();
      await input.fill("라이트");
      await palette.getByRole("option", { name: /라이트 \/ 다크 테마 전환/ }).click();
      await expect
        .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
        .toBe(false);

      await (await openSidebarActions(page)).getByRole("button", { name: "다크 테마" }).click();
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
      for (const path of ["/home", "/bots"]) {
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
      await drawer
        .getByTestId("sidebar-bots-section")
        .locator('a:not([data-testid="sidebar-add-bot-btn"])')
        .first()
        .tap();
      await expect(drawer).toBeHidden();
      await expect(page).toHaveURL(/\/bots(\/|$)/);
      const botsSurface = /\/bots\/[^/?#]+/.test(page.url())
        ? page.getByTestId("bot-workspace")
        : page.getByTestId("mobile-bots-list");
      await expect(botsSurface).toBeVisible();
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
