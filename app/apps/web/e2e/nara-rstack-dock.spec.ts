import { mkdirSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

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

function saveShotPath(filename: string, fallback: (name: string) => string): string {
  const dir = process.env.NARA_SCREENSHOT_DIR;
  if (dir) {
    mkdirSync(dir, { recursive: true });
    return join(dir, filename);
  }
  return fallback(filename);
}

let site: Server;
let siteUrl = "";

test.beforeAll(async () => {
  site = createServer((_req, res) => {
    res.writeHead(200, { "content-type": "text/html" });
    res.end(
      "<!doctype html><title>Nara Live PiP</title><body style='margin:0;height:100vh;background:#1d4ed8'><h1 style='color:white;font:40px sans-serif;padding:40px'>Live Browser Frame</h1></body>",
    );
  });
  await new Promise<void>((resolve) => site.listen(0, "127.0.0.1", resolve));
  const { port } = site.address() as AddressInfo;
  siteUrl = `http://127.0.0.1:${port}/`;
});

test.afterAll(async () => {
  await new Promise<void>((resolve) => {
    site.close(() => resolve());
    site.closeAllConnections();
  });
});

test("nara rstack header width, dock width alignment, live browser pip flow, and responsive overflow", async ({
  page,
}, info) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => localStorage.clear());

  const repo = env("CODEDEN_E2E_REPO");
  for (let i = 0; i < 12; i += 1) {
    writeFileSync(join(repo, `nara-check-${i}.txt`), `change-${i}\n`);
  }

  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  let projectId = snap.projects.find((p) => norm(p.path) === norm(repo))?.id;
  if (!projectId) {
    const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
      source: { type: "local", path: repo },
    });
    projectId = created.project.id;
  }

  const created = await api<{ sessionId: string }>(page, "POST", "/sessions", {
    projectId,
    role: "agent",
    provider: "claude",
    purpose: "Nara rstack 및 dock 검증",
    workKey: `task:nara-rstack-${Date.now()}`,
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`);

  const dock = page.locator('[data-part="dock"]').first();
  await expect(dock).toBeVisible();
  const widthToggle = page.getByTestId("nara-dock-width-toggle");
  await expect(widthToggle).toBeVisible();
  const beforeWidth = (await dock.boundingBox())?.width ?? 0;
  await widthToggle.click();
  await page.waitForTimeout(150);
  const afterWidth = (await dock.boundingBox())?.width ?? 0;
  expect(Math.abs(afterWidth - beforeWidth)).toBeGreaterThan(20);

  await page.getByRole("tab", { name: /^(브라우저|Browser)$/ }).click();
  await expect(page.getByTestId("browser-closed")).toBeVisible();
  await expect(page.getByTestId("nara-pin-pip")).toHaveCount(0);

  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-dock-1440-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  const measureDock = async (selector: string) =>
    page.evaluate((sel) => {
      const el = document.querySelector(sel);
      const parent = el?.parentElement;
      if (!el || !parent) return null;
      const d = el.getBoundingClientRect();
      const p = parent.getBoundingClientRect();
      const ps = getComputedStyle(parent);
      const parentContentWidth =
        p.width - (parseFloat(ps.paddingLeft) || 0) - (parseFloat(ps.paddingRight) || 0);
      return {
        dockWidth: d.width,
        dockRight: d.right,
        parentWidth: parentContentWidth,
        innerWidth: window.innerWidth,
        overflowX: document.documentElement.scrollWidth - window.innerWidth,
      };
    }, selector);

  const checkDockGeometry = async (width: number, selector: string) => {
    await expect
      .poll(
        async () => {
          const g = await measureDock(selector);
          if (!g) return false;
          return (
            g.dockRight <= g.innerWidth + 1 &&
            Math.abs(g.dockWidth - g.parentWidth) <= 1 &&
            g.overflowX <= 0
          );
        },
        { message: `dock geometry settled at ${width}px` },
      )
      .toBe(true);
    const geometry = await measureDock(selector);
    expect(geometry, `dock geometry at ${width}px`).toBeTruthy();
    if (geometry) {
      expect(geometry.dockRight, `dock not clipped at ${width}px`).toBeLessThanOrEqual(
        geometry.innerWidth + 1,
      );
      expect(
        Math.abs(geometry.dockWidth - geometry.parentWidth),
        `dock width matches container at ${width}px`,
      ).toBeLessThanOrEqual(1);
      expect(geometry.overflowX, `zero horizontal overflow at ${width}px`).toBeLessThanOrEqual(0);
    }
  };

  await page.setViewportSize({ width: 1023, height: 844 });
  await expect(page.locator('[data-part="dock"]')).toHaveCount(0);
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
    "zero horizontal overflow when folded at 1023px",
  ).toBeLessThanOrEqual(0);
  await page.getByRole("button", { name: /^(오른쪽 패널 토글|Toggle right panel)$/ }).click();
  await expect(page.getByTestId("right-sheet")).toBeVisible();
  await checkDockGeometry(1023, '[data-testid="right-sheet"] [data-part="dock"]');

  await page.setViewportSize({ width: 1100, height: 844 });
  await expect(page.getByTestId("right-sheet")).toBeVisible();
  await checkDockGeometry(1100, '[data-testid="right-sheet"] [data-part="dock"]');

  await page.setViewportSize({ width: 1180, height: 844 });
  await expect(page.getByTestId("right-sheet")).toHaveCount(0);
  await expect(page.locator('[data-part="dock"]').first()).toBeVisible();
  await checkDockGeometry(1180, '[data-part="dock"]');

  await page.setViewportSize({ width: 1100, height: 844 });
  await page.waitForTimeout(150);
  await page.screenshot({
    path: saveShotPath("nara-1100-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await api(page, "POST", `/sessions/${created.sessionId}/browser/open`, { url: siteUrl });
  await api(page, "POST", `/sessions/${created.sessionId}/browser/navigate`, { url: siteUrl });
  await expect(page.getByTestId("browser-panel")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId("browser-canvas")).toHaveAttribute("data-has-frame", "1", {
    timeout: 30_000,
  });

  const pinPip = page.getByTestId("nara-pin-pip");
  await expect(pinPip).toBeVisible();
  await pinPip.click();

  const rstack = page.getByTestId("nara-rstack");
  const overview = page.getByTestId("nara-overview-card");
  const pip = page.getByTestId("nara-pip");
  await expect(rstack).toBeVisible();
  await expect(overview).toBeVisible();
  await expect(pip).toBeVisible();

  const pipImg = page.locator('[data-testid="nara-pip-body"] img');
  await expect(pipImg).toBeVisible();
  const imgSrc = await pipImg.getAttribute("src");
  expect(imgSrc?.startsWith("data:image/")).toBe(true);

  const stackCheck = await page.evaluate(() => {
    const header = document.querySelector('[data-chat-header="true"]');
    const actions = document.querySelector('[data-testid="ambient-actions"]');
    const ov = document.querySelector('[data-testid="nara-overview-card"]');
    const p = document.querySelector('[data-testid="nara-pip"]');
    const body = document.querySelector('[data-testid="thread-body-below-header"]');
    if (!header || !actions || !ov || !p || !body) return null;
    const h = header.getBoundingClientRect();
    const a = actions.getBoundingClientRect();
    const o = ov.getBoundingClientRect();
    const pr = p.getBoundingClientRect();
    return {
      headerRight: h.right,
      headerBottom: h.bottom,
      actionsRight: a.right,
      bodyContentRight:
        body.getBoundingClientRect().right - parseFloat(getComputedStyle(body).paddingRight),
      overviewLeft: o.left,
      overviewTop: o.top,
      overviewBottom: o.bottom,
      pipTop: pr.top,
      innerWidth: window.innerWidth,
    };
  });
  expect(stackCheck).toBeTruthy();
  if (stackCheck) {
    expect(stackCheck.headerRight, "chat header spans full width").toBeGreaterThanOrEqual(
      stackCheck.innerWidth - 1,
    );
    expect(stackCheck.headerRight, "chat header does not overflow").toBeLessThanOrEqual(
      stackCheck.innerWidth + 1,
    );
    expect(stackCheck.actionsRight, "header actions stay inside viewport").toBeLessThanOrEqual(
      stackCheck.innerWidth,
    );
    expect(stackCheck.bodyContentRight, "thread body ends left of overview").toBeLessThanOrEqual(
      stackCheck.overviewLeft,
    );
    expect(stackCheck.overviewTop, "overview starts below header").toBeGreaterThanOrEqual(
      stackCheck.headerBottom - 1,
    );
    expect(stackCheck.overviewBottom, "overview and pip do not overlap").toBeLessThanOrEqual(
      stackCheck.pipTop + 0.5,
    );
  }

  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-pip-live-1440-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.evaluate(() => {
    document.documentElement.classList.remove("dark");
    document.documentElement.setAttribute("data-theme", "light");
  });
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-rstack-1440-light.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.getByTestId("nara-pip-toggle").click();
  await expect(pip).toHaveAttribute("data-pip-collapsed", "true");
  const collapsedHeight = (await pip.boundingBox())?.height ?? 0;
  expect(collapsedHeight).toBeGreaterThanOrEqual(44);
  expect(collapsedHeight).toBeLessThanOrEqual(52);

  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });
  await page.setViewportSize({ width: 1100, height: 844 });
  await expect(pip).toBeHidden();
  const strip = page.getByTestId("nara-pip-strip");
  await expect(strip).toBeVisible();
  await strip.click();
  await expect(page.getByTestId("browser-panel")).toBeVisible({ timeout: 15_000 });
  await expect(pip).toHaveCount(0);

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByRole("button", { name: /^(오른쪽 패널 토글|Toggle right panel)$/ }).click();
  await page.getByTestId("nara-overview-toggle-changes").click();
  await expect(page.getByText("nara-check-7.txt")).toBeVisible();
  await expect(page.getByText("nara-check-11.txt")).toBeVisible();
  await page.setViewportSize({ width: 1440, height: 500 });
  await page.waitForTimeout(180);
  const scrollEl = page.getByTestId("nara-overview-scroll");
  await expect(scrollEl).toHaveAttribute("data-fade-down", "true");
  await scrollEl.evaluate((el) => {
    el.scrollTop = el.scrollHeight;
  });
  await page.waitForTimeout(100);
  await expect(scrollEl).toHaveAttribute("data-fade-up", "true");
  await page.getByTestId("nara-overview-toggle-changes").click();
  await expect(page.getByText("nara-check-7.txt")).toHaveCount(0);
  await expect(page.getByText("nara-check-11.txt")).toHaveCount(0);

  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(220);
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);
  await page.screenshot({
    path: saveShotPath("nara-390-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.setViewportSize({ width: 320, height: 844 });
  await page.waitForTimeout(220);
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);
  await page.screenshot({
    path: saveShotPath("nara-320-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.evaluate(() => {
    document.documentElement.classList.remove("dark");
    document.documentElement.setAttribute("data-theme", "light");
  });
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-320-light.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });
});
