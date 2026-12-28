import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { type Browser, type BrowserContext, expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";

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

const WIDE = { width: 1280, height: 800 };
const PHONE = { width: 390, height: 844 };
const KEYBOARD = { width: 390, height: 520 };
const COMPACT = { width: 360, height: 740 };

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
      await expectComposerValue(page.getByLabel(MESSAGE), draft);
      await expect.poll(() => isFocused(page), `${label} focus after reload`).toBe(true);
      await expectNoHorizontalScroll(page, label);
      await capture(page, `1-reload-${label.replaceAll(" ", "-")}`);
    }

    await page.getByLabel(MESSAGE).blur();
    await page.setViewportSize(COMPACT);
    await page.reload();
    await expectComposerValue(page.getByLabel(MESSAGE), draft);
    await page.waitForTimeout(500);
    expect(await isFocused(page), "an unfocused composer stays unfocused after reload").toBe(false);
    await capture(page, "1-reload-unfocused-360x740");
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
      await sheet.getByRole("tab", { name: /^(할 일|To-do)$/ }).tap();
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
      await sheet.getByRole("button", { name: /^(Close panel|패널 닫기)$/ }).tap();
      await expect(sheet).toBeHidden();
    };

    let createRequests = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().endsWith(`/sessions/${sessionId}/work-items`)) {
        createRequests += 1;
      }
    });
    const expectStillReadOnly = async (label: string) => {
      await page.getByRole("button", { name: TOGGLE_PANEL }).tap();
      const sheet = page.getByTestId("right-sheet");
      await sheet.getByRole("tab", { name: /^(할 일|To-do)$/ }).tap();
      await expect(sheet.getByTestId("work-items-readonly-banner"), label).toBeVisible();
      await expect(sheet.getByTestId("work-item-title-input"), label).toBeDisabled();
      await expect(sheet.getByTestId("work-item-create-btn"), label).toBeDisabled();
      await capture(page, `4-readonly-${label.replaceAll(" ", "-")}`);
      await sheet.getByRole("button", { name: /^(Close panel|패널 닫기)$/ }).tap();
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
    await expectStillReadOnly("c46 readonly after back");

    await page.goForward();
    await expect(page).toHaveURL(/\/inbox$/);
    await page.goBack();
    await page.setViewportSize(COMPACT);
    await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await expectStillReadOnly("c46 readonly after back at 360");

    expect(createRequests).toBe(1);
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
