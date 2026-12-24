import { expect, type Page, test } from "@playwright/test";
import { startProxiedServer } from "./support/proxied-server";
import type { startE2eServer } from "./support/server";

async function setup(
  page: Page,
  server: Awaited<ReturnType<typeof startE2eServer>>,
  theme: "light" | "dark",
) {
  const headers = { authorization: `Bearer ${server.token}` };
  await page.goto(server.launchUrl);
  const setup = await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
  expect(setup.ok()).toBe(true);
  const settings = await page.request.patch(`${server.url}/api/settings`, {
    headers,
    data: { appearance: { theme, language: "ko" } },
  });
  expect(settings.ok()).toBe(true);
  const created = await page.request.post(`${server.url}/api/projects`, {
    headers,
    data: { source: { type: "local", path: server.repo } },
  });
  expect(created.ok()).toBe(true);
  const { project } = await created.json();
  await page.goto(`${server.url}/projects/${project.id}/new`);
  await expect(page.getByTestId("new-session")).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("lang", "ko");
  await expect
    .poll(() => page.locator("html").evaluate((e) => e.classList.contains("dark")))
    .toBe(theme === "dark");
}

for (const theme of ["light", "dark"] as const) {
  test(`wait for the first snapshot, then resume the requested screen in ${theme} mode`, async ({
    page,
  }, info) => {
    const server = await startProxiedServer({ useAfStub: true });
    try {
      await setup(page, server, theme);
      for (const [width, height] of [
        [360, 740],
        [390, 844],
        [1280, 800],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        const { promise, resolve } = Promise.withResolvers<void>();
        const requested = page.waitForRequest("**/api/snapshot*");
        server.onPageRequest(
          "/api/snapshot",
          async () => {
            await promise;
            return undefined;
          },
          { times: 1 },
        );
        const target = page.url();
        const waiting = page.getByTestId("initial-connection");
        try {
          await page.reload({ waitUntil: "domcontentloaded" });
          await requested;
          await expect(waiting.getByRole("status")).toHaveText("서버에 연결하고 있습니다");
          expect(await page.locator("html").evaluate((e) => e.classList.contains("dark"))).toBe(
            theme === "dark",
          );
          const logo = waiting.locator('[data-slot="brand-logo"]');
          await expect(logo).toBeVisible();
          await expect
            .poll(() =>
              logo.evaluate((el) => el instanceof HTMLImageElement && el.naturalWidth > 0),
            )
            .toBe(true);
          await expect(waiting.getByRole("timer")).toHaveAttribute("aria-live", "off");
          await expect(waiting.getByRole("timer")).toHaveText(/^[1-9]\d*초 경과 · 대기 중$/);
          const spacing = await waiting.getByRole("status").evaluate((title) => {
            const logo = title.previousElementSibling?.getBoundingClientRect();
            const timer = title.nextElementSibling?.getBoundingClientRect();
            const box = title.getBoundingClientRect();
            if (!logo || !timer) throw Error("Missing connection elements");
            return {
              logo: logo.width,
              margin: getComputedStyle(title).marginTop,
              gap: box.top - logo.bottom,
              timer: timer.top - box.bottom,
              center: (logo.top + timer.bottom - innerHeight) / 2,
            };
          });
          console.log(JSON.stringify({ theme, width, height, ...spacing }));
          await info.attach(`layout-${theme}-${width}`, {
            body: JSON.stringify(spacing),
            contentType: "application/json",
          });
          expect(spacing.logo).toBe(66);
          expect(spacing.gap).toBeCloseTo(22, 0);
          expect(spacing.timer).toBeCloseTo(14, 0);
          expect(Math.abs(spacing.center)).toBeLessThanOrEqual(2);
          await expect(page.locator("[data-e810-shell]")).toHaveCount(0);
          await expect(waiting.getByRole("button")).toHaveCount(0);
          await expect(waiting).not.toContainText("오프라인");
          await expect(waiting).toBeInViewport({ ratio: 1 });
          expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
          await page.screenshot({
            path: info.outputPath(`waiting-${theme}-${width}.png`),
            animations: "disabled",
          });
        } finally {
          resolve();
        }
        await expect(page.getByTestId("new-session")).toBeVisible();
        await expect(waiting).toHaveCount(0);
        await expect(page).toHaveURL(target);
        await page.screenshot({
          path: info.outputPath(`resume-${theme}-${width}.png`),
          animations: "disabled",
        });
      }
    } finally {
      await server.stop();
    }
  });
}

test("authentication failure goes to the existing sign-in notice", async ({ page }) => {
  const server = await startProxiedServer({ useAfStub: true });
  try {
    await setup(page, server, "light");
    server.onPageRequest("/api/snapshot", () => ({
      status: 401,
      json: { error: "unauthorized" },
    }));
    await page.reload();
    await expect(page.getByTestId("unauthorized")).toBeVisible();
    await expect(page.getByTestId("initial-connection")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("an unfinished setup proceeds to setup after the first snapshot", async ({ page }) => {
  const server = await startProxiedServer({ useAfStub: true });
  const hold = Promise.withResolvers<void>();
  try {
    server.onPageRequest(
      "/api/snapshot",
      async () => {
        await hold.promise;
        return undefined;
      },
      { times: 1 },
    );
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await expect(page.getByTestId("initial-connection")).toBeVisible();
    hold.resolve();
    await expect.poll(() => new URL(page.url()).pathname).toBe("/setup");
    await expect(page.getByTestId("initial-connection")).toHaveCount(0);
  } finally {
    hold.resolve();
    await server.stop();
  }
});

test("a failed first read and its retry leave the workspace available", async ({ page }, info) => {
  const server = await startProxiedServer({ useAfStub: true });
  const hold = Promise.withResolvers<void>();
  try {
    await setup(page, server, "light");
    let reads = 0;
    server.onPageRequest("/api/snapshot", async () => {
      if (++reads === 1) return { status: 503, json: { error: "temporarily unavailable" } };
      await hold.promise;
      return undefined;
    });
    await page.reload({ waitUntil: "domcontentloaded" });
    await expect.poll(() => reads).toBeGreaterThanOrEqual(2);
    await expect(page.getByTestId("initial-connection")).toHaveCount(0);
    await expect(page.locator("[data-e810-shell]")).toBeVisible();
    await page.screenshot({ path: info.outputPath("failed.png") });
    hold.resolve();
    await expect(page.getByTestId("new-session")).toBeVisible();
  } finally {
    hold.resolve();
    await server.stop();
  }
});

test("going offline while waiting leaves the connection screen", async ({
  page,
  context,
}, info) => {
  const server = await startProxiedServer({ useAfStub: true });
  const hold = Promise.withResolvers<void>();
  try {
    await setup(page, server, "light");
    server.onPageRequest(
      "/api/snapshot",
      async () => {
        await hold.promise;
        return undefined;
      },
      { times: 1 },
    );
    await page.reload({ waitUntil: "domcontentloaded" });
    await expect(page.getByTestId("initial-connection")).toBeVisible();
    await context.setOffline(true);
    await expect(page.getByTestId("initial-connection")).toHaveCount(0);
    await expect(page.locator("[data-e810-shell]")).toBeVisible();
    await expect(page.getByText("오프라인", { exact: true }).first()).toBeVisible();
    await page.screenshot({ path: info.outputPath("offline.png") });
    await context.setOffline(false);
    await expect(page.getByTestId("initial-connection")).toHaveCount(0);
    hold.resolve();
    await expect(page.getByTestId("new-session")).toBeVisible();
  } finally {
    hold.resolve();
    await context.setOffline(false);
    await server.stop();
  }
});
