import { mkdirSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { type Browser, type BrowserContext, expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const EVIDENCE = process.env.AF_EVIDENCE_DIR ?? "";

async function capture(page: Page, name: string) {
  if (!EVIDENCE) return;
  mkdirSync(EVIDENCE, { recursive: true });
  await page.screenshot({ path: join(EVIDENCE, `${name}.png`) });
}

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(
  page: Page,
  method: string,
  path: string,
  body?: unknown,
  token = env("CODEDEN_E2E_TOKEN"),
  base = env("CODEDEN_E2E_URL"),
): Promise<T> {
  const res = await page.request.fetch(`${base}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function projectId(page: Page): Promise<string> {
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

async function expectNoHorizontalScroll(page: Page, label: string) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow, `${label} scrolls sideways`).toBeLessThanOrEqual(0);
}

const MESSAGE = /^(Message|메시지)$/;
const TOGGLE_PANEL = /^(Toggle right panel|오른쪽 패널 토글)$/;
const DETAILS_TAB = /^(세부 정보|Details)$/;

const WIDE = { width: 1280, height: 800 };
const DESKTOP = { width: 1440, height: 900 };
const PHONE = { width: 390, height: 844 };
const KEYBOARD = { width: 390, height: 520 };
const COMPACT = { width: 360, height: 740 };
const LANDSCAPE = { width: 1180, height: 820 };

async function touchContext(
  browser: Browser,
  viewport: { width: number; height: number },
  headers?: Record<string, string>,
) {
  const context = await browser.newContext({
    viewport,
    isMobile: viewport.width < 768,
    hasTouch: true,
    extraHTTPHeaders: headers,
    recordVideo: EVIDENCE ? { dir: join(EVIDENCE, "video"), size: viewport } : undefined,
  });
  const page = await context.newPage();
  if (!headers) await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  return { context, page };
}

async function isFocused(page: Page) {
  return page.getByLabel(MESSAGE).evaluate((el) => document.activeElement === el);
}

async function expectUsableTarget(page: Page, target: RegExp) {
  await expect(page).toHaveURL(target);
  await expect(page.getByTestId("right-sheet")).toHaveCount(0);
  await expect(page.getByTestId("mobile-nav")).toHaveCount(0);
  await page.getByLabel(MESSAGE).click();
  await expect.poll(() => isFocused(page)).toBe(true);
}

async function openDetailsTab(page: Page) {
  const sheet = page.getByTestId("right-sheet");
  await page.getByRole("button", { name: TOGGLE_PANEL }).tap();
  await sheet.getByRole("tab", { name: DETAILS_TAB }).first().tap();
  return sheet;
}

type Undersized = { screen: string; what: string; width: number; height: number };

async function undersizedTargets(page: Page, screen: string): Promise<Undersized[]> {
  const found = await page.evaluate(() => {
    const selector = [
      "a[href]",
      "button",
      "input:not([type=hidden])",
      "select",
      "textarea",
      "summary",
      '[role="button"]',
      '[role="link"]',
      '[role="tab"]',
      '[role="menuitem"]',
      '[role="option"]',
      '[role="checkbox"]',
      '[role="radio"]',
    ].join(",");
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const isClippedOut = (el: HTMLElement, r: DOMRect) => {
      if (r.right <= 0 || r.left >= vw) {
        let node = el.parentElement;
        while (node) {
          const ps = getComputedStyle(node);
          if (
            (ps.overflowX === "auto" || ps.overflowX === "scroll") &&
            node.scrollWidth > node.clientWidth + 1
          ) {
            return false;
          }
          node = node.parentElement;
        }
        return true;
      }
      if (r.bottom <= 0 || r.top >= vh) {
        if (document.documentElement.scrollHeight > vh + 1) return false;
        let node = el.parentElement;
        while (node) {
          const ps = getComputedStyle(node);
          if (
            (ps.overflowY === "auto" || ps.overflowY === "scroll") &&
            node.scrollHeight > node.clientHeight + 1
          ) {
            return false;
          }
          node = node.parentElement;
        }
        return true;
      }
      return false;
    };
    const seen = new Map<HTMLElement, { what: string; width: number; height: number }>();
    const scan = () => {
      for (const el of document.querySelectorAll<HTMLElement>(selector)) {
        if (seen.has(el)) continue;
        if (el.closest('[inert], [aria-hidden="true"]')) continue;
        if (el.matches(":disabled, [aria-disabled='true']")) continue;
        if (el.matches('[data-testid="info-hint"], [role="switch"], [data-slot="switch"]')) {
          continue;
        }
        const style = getComputedStyle(el);
        if (style.visibility === "hidden" || style.pointerEvents === "none") continue;
        if (style.display === "inline") continue;
        const r = el.getBoundingClientRect();
        if (r.width <= 1 || r.height <= 1) continue;
        if (isClippedOut(el, r)) continue;
        if (Math.min(r.width, r.height) < 43.5) {
          const name =
            el.getAttribute("aria-label") ??
            el.getAttribute("data-testid") ??
            el.textContent?.trim().slice(0, 40) ??
            "";
          seen.set(el, {
            what: `${el.tagName.toLowerCase()} "${name}"`,
            width: Math.round(r.width * 10) / 10,
            height: Math.round(r.height * 10) / 10,
          });
        }
      }
    };
    scan();
    const scrollers = [...document.querySelectorAll<HTMLElement>("*")].filter((node) => {
      const style = getComputedStyle(node);
      return (
        (style.overflowY === "auto" || style.overflowY === "scroll") &&
        node.scrollHeight > node.clientHeight + 1
      );
    });
    const saved = scrollers.map((node) => [node, node.scrollTop] as const);
    for (const node of scrollers) {
      node.scrollTop = node.scrollHeight;
    }
    const savedDocTop = document.documentElement.scrollTop;
    if (document.documentElement.scrollHeight > vh + 1) {
      window.scrollTo(0, document.documentElement.scrollHeight);
    }
    scan();
    for (const [node, top] of saved) {
      node.scrollTop = top;
    }
    if (savedDocTop !== document.documentElement.scrollTop) {
      window.scrollTo(0, savedDocTop);
    }
    return [...seen.values()];
  });
  return found.map((item) => ({ screen, ...item }));
}

const FEED_LATEST = "99.0.0";

interface UpdateFeed {
  url: string;
  hits: () => number;
  close: () => Promise<void>;
}

async function startUpdateFeed(): Promise<UpdateFeed> {
  let hits = 0;
  const feed = createServer((req, res) => {
    if (
      req.method !== "GET" ||
      new URL(req.url ?? "/", "http://127.0.0.1").pathname !== "/latest.json"
    ) {
      res.writeHead(404);
      res.end();
      return;
    }
    hits += 1;
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ product: "agentflow-desk", version: FEED_LATEST, notes: [] }));
  });
  await new Promise<void>((resolve) => feed.listen(0, "127.0.0.1", () => resolve()));
  const port = (feed.address() as AddressInfo).port;
  return {
    url: `http://127.0.0.1:${port}/latest.json`,
    hits: () => hits,
    close: () =>
      new Promise<void>((resolve) => {
        feed.closeAllConnections();
        feed.close(() => resolve());
      }),
  };
}

async function startUpdateServer(feedUrl: string): Promise<E2eServer> {
  return startE2eServer({
    legacyFixture: true,
    env: (_base, baseEnv) => {
      const next: NodeJS.ProcessEnv = { ...baseEnv, AFDESK_UPDATE_CHECK_URL: feedUrl };
      delete next.CODEDEN_UPDATE_CHECK;
      delete next.AFDESK_UPDATE_CHECK;
      return next;
    },
  });
}

async function seedForkWithAvailableUpdate(page: Page, server: E2eServer, feed: UpdateFeed) {
  const call = <T>(method: string, path: string, body?: unknown) =>
    api<T>(page, method, path, body, server.token, server.url);
  await call("POST", "/setup/complete", {});
  const created = await call<{ project: { id: string } }>("POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const started = await call<{ status: string; sessionId: string }>("POST", "/sessions", {
    projectId: created.project.id,
    role: "agent",
    provider: "claude",
    purpose: "C46 update notice target",
    workKey: `task:e2e-c46-1456-${Date.now()}`,
    text: "Say hello with an update notice",
  });
  expect(started.status).toBe("started");
  const fork = await call<{ session: { id: string } }>(
    "POST",
    `/sessions/${started.sessionId}/fork`,
    {},
  );
  expect(fork.session.id).not.toBe(started.sessionId);
  const refreshed = await call<{
    latest: string | null;
    updateAvailable: boolean;
    enabled: boolean;
  }>("GET", "/updates?refresh=1");
  expect(refreshed.enabled).toBe(true);
  expect(refreshed.latest).toBe(FEED_LATEST);
  expect(refreshed.updateAvailable).toBe(true);
  expect(feed.hits()).toBeGreaterThan(0);
  return { sessionId: started.sessionId, forkId: fork.session.id };
}

let project = "";
let sessionId = "";
let forkId = "";

test.beforeAll(async ({ browser }) => {
  const page = await browser.newPage();
  await api(page, "POST", "/setup/complete", {});
  project = await projectId(page);
  const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId: project,
    role: "agent",
    provider: "claude",
    purpose: "C46 transition target",
    workKey: `task:e2e-c46-852-${Date.now()}`,
    text: "Say hello across widths",
  });
  expect(started.status).toBe("started");
  sessionId = started.sessionId;
  const fork = await api<{ session: { id: string } }>(
    page,
    "POST",
    `/sessions/${sessionId}/fork`,
    {},
  );
  forkId = fork.session.id;
  expect(forkId).not.toBe(sessionId);
  await page.close();
});

test("reload after each width and keyboard transition keeps the run, draft and focus (#852)", async ({
  browser,
}) => {
  const { context, page } = await touchContext(browser, WIDE);
  try {
    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);
    const draft = "c46-reload-draft-852";
    await page.getByLabel(MESSAGE).fill(draft);
    await page.getByLabel(MESSAGE).focus();

    for (const [label, viewport] of [
      ["phone 390x844", PHONE],
      ["phone keyboard 390x520", KEYBOARD],
      ["compact 360x740", COMPACT],
      ["wide 1280x800", WIDE],
    ] as const) {
      await page.setViewportSize(viewport);
      await page.reload();
      await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
      await expect(page.getByLabel(MESSAGE), label).toHaveValue(draft);
      await expect.poll(() => isFocused(page), `${label} focus after reload`).toBe(true);
      await expectNoHorizontalScroll(page, label);
      await capture(page, `1-reload-${label.replaceAll(" ", "-")}`);
    }

    await page.getByLabel(MESSAGE).blur();
    await page.setViewportSize(COMPACT);
    await page.reload();
    await expect(page.getByLabel(MESSAGE)).toHaveValue(draft);
    await page.waitForTimeout(500);
    expect(await isFocused(page), "an unfocused composer stays unfocused after reload").toBe(false);
    await capture(page, "1-reload-unfocused-360x740");
  } finally {
    await context.close();
  }
});

test("drawer, rail and side panel all reach the same run (#852)", async ({ browser }) => {
  const target = new RegExp(`/sessions/${sessionId}$`);
  const reached: string[] = [];

  const phone = await touchContext(browser, PHONE);
  try {
    const { page } = phone;
    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    await page.getByTestId("mobile-nav-button").tap();
    const drawer = page.getByTestId("mobile-nav");
    await expect(drawer).toBeVisible();
    await capture(page, "2-drawer-390-open");
    await drawer.locator(`[data-session-id="${sessionId}"] a`).first().tap();
    await expect(drawer).toBeHidden();
    await expectUsableTarget(page, target);
    await capture(page, "2-drawer-390-target");
    reached.push(new URL(page.url()).pathname);

    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${forkId}`);
    const sheet = await openDetailsTab(page);
    await capture(page, "2-side-panel-390-details");
    await sheet.locator(`a[href="/sessions/${sessionId}"]`).tap();
    await expect(sheet).toBeHidden();
    await expectUsableTarget(page, target);
    await expectNoHorizontalScroll(page, "side panel target");
    await capture(page, "2-side-panel-390-target");
    reached.push(new URL(page.url()).pathname);
  } finally {
    await phone.context.close();
  }

  const landscape = await touchContext(browser, LANDSCAPE);
  try {
    const { page } = landscape;
    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    const rail = page.getByTestId("app-sidebar-rail");
    await expect(rail).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);
    await rail.getByRole("button", { name: /^(Expand sidebar|사이드바 펼치기)$/ }).tap();
    const drawer = page.getByTestId("mobile-nav");
    await expect(drawer).toBeVisible();
    await capture(page, "2-rail-1180-expanded");
    await drawer.locator(`[data-session-id="${sessionId}"] a`).first().tap();
    await expect(drawer).toBeHidden();
    await expectUsableTarget(page, target);
    await capture(page, "2-rail-1180-target");
    reached.push(new URL(page.url()).pathname);
  } finally {
    await landscape.context.close();
  }

  const mouse = await browser.newContext({ viewport: LANDSCAPE });
  try {
    const page = await mouse.newPage();
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    await expect(page.getByTestId("app-sidebar-rail")).toHaveCount(0);
    await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);
    const sidebar = page.getByTestId("app-sidebar");
    await expect(sidebar).toBeVisible();
    await sidebar.locator(`[data-session-id="${sessionId}"] a`).first().click();
    await expectUsableTarget(page, target);
    await capture(page, "2-mouse-1180-sidebar-target");
    reached.push(new URL(page.url()).pathname);
  } finally {
    await mouse.close();
  }

  expect(reached).toEqual(Array(4).fill(`/sessions/${sessionId}`));
});

test("clicking a run link with the new-tab gesture opens the detail in its own tab and keeps the source (#852)", async ({
  browser,
}) => {
  const { context, page } = await touchContext(browser, WIDE);
  try {
    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${forkId}`);
    const draft = "c46-fork-draft-852";
    await page.getByLabel(MESSAGE).fill(draft);
    const link = page
      .getByRole("main")
      .getByText(/^Forked from/)
      .locator(`a[href="/sessions/${sessionId}"]`);
    await expect(link).toBeVisible();

    const [detail] = await Promise.all([
      context.waitForEvent("page"),
      link.click({ modifiers: ["ControlOrMeta"] }),
    ]);
    await detail.waitForLoadState("domcontentloaded");
    await expect(detail).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await expect(detail.getByLabel(MESSAGE)).toBeVisible();
    await expect(detail.getByLabel(MESSAGE)).toHaveValue("");

    await expect(page).toHaveURL(new RegExp(`/sessions/${forkId}$`));
    await expect(page.getByLabel(MESSAGE)).toHaveValue(draft);
    await capture(page, "3-new-tab-source-1280");
    await capture(detail, "3-new-tab-detail-1280");

    await detail.setViewportSize(PHONE);
    await expect(detail).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await expectNoHorizontalScroll(detail, "new tab detail at 390");
    await capture(detail, "3-new-tab-detail-390");
    await detail.close();
  } finally {
    await context.close();
  }
});

test("back navigation keeps a read-only device read-only with no side effects (#852)", async ({
  browser,
}) => {
  const owner = await browser.newPage();
  let deviceId = "";
  let context: BrowserContext | null = null;
  try {
    const { code } = await api<{ code: string }>(owner, "POST", "/network/mobile-pair", {
      scope: "mobile:readonly",
      allowLoopback: true,
    });
    const exchange = await owner.request.post(`${env("CODEDEN_E2E_URL")}/api/auth/pair/exchange`, {
      data: { code, scope: "mobile:readonly", deviceName: "c46-readonly-852" },
    });
    expect(exchange.ok(), await exchange.text()).toBe(true);
    const device = (await exchange.json()) as {
      sessionId: string;
      sessionToken: string;
      scope: string;
      boundHost: string;
    };
    deviceId = device.sessionId;
    expect(device.scope).toBe("mobile:readonly");
    const workItems = async () =>
      (await api<{ workItems: unknown[] }>(owner, "GET", `/sessions/${sessionId}/work-items`))
        .workItems.length;
    const before = await workItems();

    const opened = await touchContext(browser, PHONE, {
      authorization: `Bearer ${device.sessionToken}`,
    });
    context = opened.context;
    const { page } = opened;
    const base = `http://${device.boundHost}`;
    const attemptCreate = async (label: string) => {
      await page.getByRole("button", { name: TOGGLE_PANEL }).tap();
      const sheet = page.getByTestId("right-sheet");
      await sheet.getByRole("tab", { name: /^(작업 항목|Work Items)$/ }).tap();
      await sheet.getByTestId("work-item-title-input").fill(label);
      const [res] = await Promise.all([
        page.waitForResponse(
          (r) =>
            r.url().endsWith(`/sessions/${sessionId}/work-items`) &&
            r.request().method() === "POST",
        ),
        sheet.getByTestId("work-item-create-btn").tap(),
      ]);
      expect(res.status(), label).toBe(403);
      await expect(sheet.getByTestId("work-items-readonly-banner")).toBeVisible();
      await expect(sheet.getByTestId("work-item-create-btn")).toBeDisabled();
      await capture(page, `4-readonly-${label.replaceAll(" ", "-")}`);
      await sheet.getByRole("button", { name: "Close panel" }).tap();
      await expect(sheet).toBeHidden();
    };

    await page.goto(`${base}/sessions/${sessionId}`);
    await expect(page.getByLabel(MESSAGE)).toBeVisible();
    await attemptCreate("c46 readonly first");

    await page.getByTestId("mobile-nav-button").tap();
    await page.getByTestId("mobile-nav").locator('a[href="/inbox"]').first().tap();
    await expect(page).toHaveURL(/\/inbox$/);
    await page.goBack();
    await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await attemptCreate("c46 readonly after back");

    await page.goForward();
    await expect(page).toHaveURL(/\/inbox$/);
    await page.goBack();
    await page.setViewportSize(COMPACT);
    await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await attemptCreate("c46 readonly after back at 360");

    expect(await workItems()).toBe(before);
  } finally {
    await context?.close();
    if (deviceId) {
      await owner.request.delete(`${env("CODEDEN_E2E_URL")}/api/network/devices/${deviceId}`, {
        headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
      });
    }
    await owner.close();
  }
});

test("every visible control on the touch screens is at least 44px (#852)", async ({ browser }) => {
  const undersized: Undersized[] = [];
  for (const viewport of [PHONE, COMPACT, LANDSCAPE]) {
    const size = `${viewport.width}x${viewport.height}`;
    const { context, page } = await touchContext(browser, viewport);
    try {
      for (const [label, path] of [
        ["home", "/home"],
        ["inbox", "/inbox"],
        ["project", `/projects/${project}`],
        ["session", `/sessions/${sessionId}`],
        ["fork", `/sessions/${forkId}`],
      ] as const) {
        await page.goto(`${env("CODEDEN_E2E_URL")}${path}`);
        await page.locator("main").waitFor();
        await page.waitForTimeout(300);
        if (label === "fork" && viewport.width >= 768) {
          await expect(page.getByTestId("thread-header-fork-chip")).toBeVisible();
        }
        await expectNoHorizontalScroll(page, `${label} ${size}`);
        undersized.push(...(await undersizedTargets(page, `${label} ${size}`)));
        await capture(page, `5-touch-${label}-${size}`);
      }

      await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);
      await page.getByRole("button", { name: TOGGLE_PANEL }).tap();
      const sheet = page.getByTestId("right-sheet");
      await expect(sheet).toBeVisible();
      await page.waitForTimeout(300);
      undersized.push(...(await undersizedTargets(page, `right sheet ${size}`)));
      await capture(page, `5-touch-right-sheet-${size}`);
      await sheet.getByRole("button", { name: "Close panel" }).tap();
      await expect(sheet).toBeHidden();

      const opener =
        viewport.width < 768
          ? page.getByTestId("mobile-nav-button")
          : page
              .getByTestId("app-sidebar-rail")
              .getByRole("button", { name: /^(Expand sidebar|사이드바 펼치기)$/ });
      await opener.tap();
      await expect(page.getByTestId("mobile-nav")).toBeVisible();
      await page.waitForTimeout(300);
      undersized.push(...(await undersizedTargets(page, `drawer ${size}`)));
      await capture(page, `5-touch-drawer-${size}`);
    } finally {
      await context.close();
    }
  }
  expect(undersized).toEqual([]);
});

test("fork chip, rail update notice and large min-h utilities keep coarse >=44px without shrinking utilities or mouse sizes (#1456)", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const feed = await startUpdateFeed();
  const server = await startUpdateServer(feed.url);
  try {
    const setupPage = await browser.newPage();
    const seeded = await seedForkWithAvailableUpdate(setupPage, server, feed);
    await setupPage.close();
    const touchCtx = await browser.newContext({
      viewport: LANDSCAPE,
      isMobile: false,
      hasTouch: true,
      recordVideo: EVIDENCE ? { dir: join(EVIDENCE, "video"), size: LANDSCAPE } : undefined,
    });
    try {
      const page = await touchCtx.newPage();
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/sessions/${seeded.forkId}`);

      const forkChip = page.getByTestId("thread-header-fork-chip");
      await expect(forkChip).toBeVisible();
      const forkBox = await forkChip.boundingBox();
      expect(forkBox).not.toBeNull();
      expect(forkBox?.height ?? 0).toBeGreaterThanOrEqual(43.5);
      expect(forkBox?.width ?? 0).toBeGreaterThanOrEqual(43.5);

      const railNotice = page.getByTestId("sidebar-rail-update-notice");
      await expect(railNotice).toBeVisible();
      const railBox = await railNotice.boundingBox();
      expect(railBox).not.toBeNull();
      expect(railBox?.height ?? 0).toBeGreaterThanOrEqual(43.5);
      expect(railBox?.width ?? 0).toBeGreaterThanOrEqual(43.5);

      expect(await undersizedTargets(page, "fork with rail notice 1180x820")).toEqual([]);
      await capture(page, "6-touch-fork-and-rail-notice-1180x820");

      await forkChip.tap();
      await expect(page).toHaveURL(new RegExp(`/sessions/${seeded.sessionId}$`));

      await page.goto(`${server.url}/settings/general`);
      await page
        .getByTestId("response-style-preset-selector")
        .getByRole("button", { name: /^(Custom|직접 입력)$/ })
        .tap();
      const customTextarea = page.getByTestId("response-style-custom-textarea");
      await expect(customTextarea).toBeVisible();
      const textareaMetrics = await customTextarea.evaluate((el) => {
        const style = getComputedStyle(el);
        const rect = el.getBoundingClientRect();
        return {
          minHeight: Number.parseFloat(style.minHeight),
          height: rect.height,
        };
      });
      expect(textareaMetrics.minHeight).toBeGreaterThanOrEqual(63.5);
      expect(textareaMetrics.height).toBeGreaterThanOrEqual(63.5);

      const utilityProbe = await page.evaluate(() => {
        const host = document.createElement("div");
        const tallTextarea = document.createElement("textarea");
        tallTextarea.className = "min-h-24";
        const tallButton = document.createElement("button");
        tallButton.setAttribute("data-slot", "button");
        tallButton.className = "min-h-16";
        host.append(tallTextarea, tallButton);
        document.body.append(host);
        try {
          return {
            textareaMinHeight: Number.parseFloat(getComputedStyle(tallTextarea).minHeight),
            buttonMinHeight: Number.parseFloat(getComputedStyle(tallButton).minHeight),
          };
        } finally {
          host.remove();
        }
      });
      expect(utilityProbe.textareaMinHeight).toBeGreaterThanOrEqual(95.5);
      expect(utilityProbe.buttonMinHeight).toBeGreaterThanOrEqual(63.5);
    } finally {
      await touchCtx.close();
    }

    const mouseCtx = await browser.newContext({
      viewport: DESKTOP,
      recordVideo: EVIDENCE ? { dir: join(EVIDENCE, "video"), size: DESKTOP } : undefined,
    });
    try {
      const page = await mouseCtx.newPage();
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/sessions/${seeded.forkId}`);

      await page
        .getByTestId("app-sidebar")
        .getByRole("button", { name: /^(Collapse sidebar|사이드바 접기)$/ })
        .click();
      await expect(page.getByTestId("app-sidebar-rail")).toBeVisible();

      const forkChip = page.getByTestId("thread-header-fork-chip");
      await expect(forkChip).toBeVisible();
      const forkBox = await forkChip.boundingBox();
      expect(forkBox).not.toBeNull();
      expect(forkBox?.height ?? 0).toBeGreaterThanOrEqual(23);
      expect(forkBox?.height ?? 0).toBeLessThanOrEqual(25);

      const railNotice = page.getByTestId("sidebar-rail-update-notice");
      await expect(railNotice).toBeVisible();
      const railBox = await railNotice.boundingBox();
      expect(railBox).not.toBeNull();
      expect(railBox?.width ?? 0).toBeGreaterThanOrEqual(35);
      expect(railBox?.width ?? 0).toBeLessThanOrEqual(37);
      expect(railBox?.height ?? 0).toBeGreaterThanOrEqual(35);
      expect(railBox?.height ?? 0).toBeLessThanOrEqual(37);
      await capture(page, "6-mouse-fork-and-rail-notice-1440x900");
    } finally {
      await mouseCtx.close();
    }
  } finally {
    await server.stop();
    await feed.close();
  }
});
