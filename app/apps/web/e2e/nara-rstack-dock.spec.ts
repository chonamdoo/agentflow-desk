import { mkdirSync, writeFileSync } from "node:fs";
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

test("nara rstack header width, dock width alignment, overview scroll fade, and responsive overflow", async ({
  page,
}, info) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => localStorage.clear());

  const repo = env("CODEDEN_E2E_REPO");
  for (let i = 0; i < 8; i += 1) {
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
    provider: "codex",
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

  for (const width of [1023, 1100, 1180] as const) {
    await page.setViewportSize({ width, height: 844 });
    await page.waitForTimeout(150);
    const geometry = await page.evaluate(() => {
      const el = document.querySelector('[data-part="dock"]');
      const parent = el?.parentElement;
      if (!el || !parent) return null;
      const d = el.getBoundingClientRect();
      const p = parent.getBoundingClientRect();
      return {
        dockWidth: d.width,
        dockRight: d.right,
        parentWidth: p.width,
        innerWidth: window.innerWidth,
        overflowX: document.documentElement.scrollWidth - window.innerWidth,
      };
    });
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
  }

  await page.setViewportSize({ width: 1100, height: 844 });
  await page.waitForTimeout(150);
  await page.screenshot({
    path: saveShotPath("nara-1100-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByRole("button", { name: "Close panel" }).click();

  const rstack = page.getByTestId("nara-rstack");
  const overview = page.getByTestId("nara-overview-card");
  await expect(rstack).toBeVisible();
  await expect(overview).toBeVisible();

  const headerAndStack = await page.evaluate(() => {
    const header = document.querySelector('[data-chat-header="true"]');
    const actions = document.querySelector('[data-testid="ambient-actions"]');
    const ov = document.querySelector('[data-testid="nara-overview-card"]');
    if (!header || !actions || !ov) return null;
    const h = header.getBoundingClientRect();
    const a = actions.getBoundingClientRect();
    const o = ov.getBoundingClientRect();
    return {
      headerRight: h.right,
      headerBottom: h.bottom,
      actionsRight: a.right,
      overviewTop: o.top,
      innerWidth: window.innerWidth,
    };
  });
  expect(headerAndStack).toBeTruthy();
  if (headerAndStack) {
    expect(headerAndStack.headerRight, "chat header spans full width").toBeGreaterThanOrEqual(
      headerAndStack.innerWidth - 1,
    );
    expect(headerAndStack.headerRight, "chat header does not overflow").toBeLessThanOrEqual(
      headerAndStack.innerWidth + 1,
    );
    expect(headerAndStack.actionsRight, "header actions stay inside viewport").toBeLessThanOrEqual(
      headerAndStack.innerWidth,
    );
    expect(headerAndStack.overviewTop, "overview starts below header").toBeGreaterThanOrEqual(
      headerAndStack.headerBottom - 1,
    );
  }

  for (const theme of ["dark", "light"] as const) {
    await page.evaluate((nextTheme) => {
      document.documentElement.classList.toggle("dark", nextTheme === "dark");
      document.documentElement.setAttribute("data-theme", nextTheme);
    }, theme);
    await page.waitForTimeout(220);
    await page.screenshot({
      path: saveShotPath(`nara-rstack-1440-${theme}.png`, (n) => info.outputPath(n)),
      animations: "disabled",
    });
  }

  await page.getByTestId("nara-overview-toggle-changes").click();
  await expect(page.getByText("nara-check-7.txt")).toBeVisible();
  await page.setViewportSize({ width: 1440, height: 380 });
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

  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(220);
  const overflow390 = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow390).toBeLessThanOrEqual(0);
  await page.screenshot({
    path: saveShotPath("nara-390-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.setViewportSize({ width: 320, height: 844 });
  await page.waitForTimeout(220);
  const overflow320 = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow320).toBeLessThanOrEqual(0);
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
