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

test("nara rstack, overview scroll, pip collapse, and dock width toggle", async ({
  page,
}, info) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => localStorage.clear());

  const repo = env("CODEDEN_E2E_REPO");
  for (let i = 0; i < 6; i += 1) {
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
  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-dock-1440-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });
  const pinPip = page.getByTestId("nara-pin-pip");
  await expect(pinPip).toBeVisible();
  await pinPip.click();

  const rstack = page.getByTestId("nara-rstack");
  const pip = page.getByTestId("nara-pip");
  await expect(rstack).toBeVisible();
  await expect(pip).toBeVisible();
  const overview = page.getByTestId("nara-overview-card");
  await expect(overview).toBeVisible();

  const ovBox = await overview.boundingBox();
  const pipBox = await pip.boundingBox();
  expect(ovBox && pipBox).toBeTruthy();
  if (ovBox && pipBox) {
    expect(ovBox.y + ovBox.height, "overview and pip must not overlap").toBeLessThanOrEqual(
      pipBox.y + 0.5,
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

  const expandedHeight = (await pip.boundingBox())?.height ?? 0;
  await page.getByTestId("nara-pip-toggle").click();
  await expect(pip).toHaveAttribute("data-pip-collapsed", "true");
  const collapsedHeight = (await pip.boundingBox())?.height ?? 0;
  expect(collapsedHeight, "collapsed pip bar must be ~48px").toBeGreaterThanOrEqual(44);
  expect(collapsedHeight, "collapsed pip bar must be ~48px").toBeLessThanOrEqual(52);
  expect(collapsedHeight).toBeLessThan(expandedHeight);

  await page.getByTestId("nara-pip-toggle").click();
  await expect(pip).toHaveAttribute("data-pip-collapsed", "false");
  const restoredHeight = (await pip.boundingBox())?.height ?? 0;
  expect(Math.abs(restoredHeight - expandedHeight)).toBeLessThanOrEqual(2);

  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });
  await page.setViewportSize({ width: 1100, height: 844 });
  await expect(pip).toBeHidden();
  await expect(page.getByTestId("nara-pip-strip")).toBeVisible();
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-1100-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-390-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });

  await page.setViewportSize({ width: 320, height: 844 });
  await page.waitForTimeout(220);
  await page.screenshot({
    path: saveShotPath("nara-320-dark.png", (n) => info.outputPath(n)),
    animations: "disabled",
  });
});
