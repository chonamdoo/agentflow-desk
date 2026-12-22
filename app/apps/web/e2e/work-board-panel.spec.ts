import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

const auth = () => ({ authorization: `Bearer ${server.token}` });

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

test.beforeEach(async ({ page }) => {
  await page.goto(server.launchUrl);
  const res = await page.request.fetch(`${server.url}/api/setup/complete`, {
    method: "POST",
    headers: auth(),
    data: {},
  });
  expect(res.status()).toBeLessThan(300);
});

async function createBot(page: Page, displayName: string, slug: string): Promise<string> {
  const res = await page.request.post(`${server.url}/api/bots`, {
    headers: auth(),
    data: { displayName, slug, role: "researcher" },
  });
  expect(res.status()).toBe(201);
  return ((await res.json()) as { bot: { botId: string } }).bot.botId;
}

async function createRun(page: Page, botId: string, runId: string, state: string): Promise<void> {
  const res = await page.request.post(`${server.url}/api/bots/${botId}/runs`, {
    headers: auth(),
    data: { runId, domain: "custom", state },
  });
  expect(res.status(), await res.text()).toBe(201);
}

test("work board collapsible panel shows a created bot run and persists after reload", async ({
  page,
}) => {
  const botId = await createBot(page, "Work Board Bot", "work-board-bot");
  await createRun(page, botId, "wb-e2e-run-1", "RUNNING");

  const defaultRes = await page.request.fetch(`${server.url}/api/bots/board`, {
    headers: auth(),
  });
  expect(defaultRes.status()).toBe(200);
  const defaultJson = (await defaultRes.json()) as Record<string, unknown>;
  expect(Array.isArray(defaultJson.items)).toBe(true);
  expect(Array.isArray(defaultJson.bots)).toBe(true);
  expect(Array.isArray(defaultJson.approvals)).toBe(true);
  expect("rows" in defaultJson).toBe(false);

  const unauthSnapRes = await fetch(`${server.url}/api/bots/board?view=snapshot`);
  expect(unauthSnapRes.status).toBe(401);

  await page.goto(`${server.url}/bots`);
  const toggle = page.getByTestId("work-board-toggle");
  await expect(toggle).toBeVisible();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(toggle).toContainText("진행 중 1");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  const row = page.getByTestId("work-board-row-bot:wb-e2e-run-1");
  await expect(row).toBeVisible();
  await expect(row).toContainText("Work Board Bot");

  await page.reload();
  const toggleAfterReload = page.getByTestId("work-board-toggle");
  await expect(toggleAfterReload).toBeVisible();
  await expect(toggleAfterReload).toContainText("진행 중 1");
  await toggleAfterReload.click();
  await expect(page.getByTestId("work-board-row-bot:wb-e2e-run-1")).toBeVisible();
});

test("work board retries a failed load, pages without duplicates and fits both themes", async ({
  page,
}, testInfo) => {
  const botId = await createBot(page, "Paging Bot", "paging-bot");
  for (let index = 0; index < 55; index += 1) {
    await createRun(page, botId, `wb-page-${index}`, "RUNNING");
  }

  const snapshotUrl = "**/api/bots/board?view=snapshot*";
  await page.route(snapshotUrl, (route) => route.abort());
  await page.goto(`${server.url}/bots`);
  await page.getByTestId("work-board-toggle").click();
  await expect(page.getByTestId("work-board-error")).toBeVisible();
  await page.unroute(snapshotUrl);
  await page.getByTestId("work-board-retry").click();
  await expect(page.getByTestId("work-board-error")).toHaveCount(0);

  const rows = page.locator('[data-testid^="work-board-row-bot:"]');
  await expect(rows).toHaveCount(50);
  await expect(page.getByTestId("work-board-row-bot:wb-page-0")).toHaveCount(0);
  await page.getByTestId("work-board-load-more").click();
  await expect(page.getByTestId("work-board-row-bot:wb-page-0")).toBeVisible();
  await expect(page.getByTestId("work-board-load-more")).toHaveCount(0);
  const ids = await rows.evaluateAll((els) => els.map((el) => el.getAttribute("data-testid")));
  expect(new Set(ids).size).toBe(ids.length);
  expect(ids.filter((id) => id?.includes("wb-page-"))).toHaveLength(55);

  await createRun(page, botId, "wb-live", "RUNNING");
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(page.getByTestId("work-board-row-bot:wb-live")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-page-0")).toBeVisible();

  for (const theme of ["light", "dark"]) {
    await page.evaluate((mode) => {
      document.documentElement.dataset.theme = mode;
      document.documentElement.classList.toggle("dark", mode === "dark");
    }, theme);
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: 900 });
      const panel = page.getByTestId("work-board-panel");
      await expect(panel).toBeVisible();
      const overflow = await panel.evaluate((el) => ({
        panel: el.scrollWidth - el.clientWidth,
        page: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      }));
      expect(overflow.panel).toBeLessThanOrEqual(1);
      expect(overflow.page).toBeLessThanOrEqual(1);
      await page.getByTestId("bots-content-scroll").evaluate((el) => el.scrollTo({ top: 0 }));
      await page.screenshot({ path: testInfo.outputPath(`work-board-${theme}-${width}.png`) });
    }
  }
});

test("work board recovers without losing a run when the server refuses a stale cursor", async ({
  page,
}) => {
  const botId = await createBot(page, "Stale Bot", "stale-bot");
  for (let index = 0; index < 51; index += 1) {
    await createRun(page, botId, `wb-stale-${index}`, "RUNNING");
  }
  await page.goto(`${server.url}/bots`);
  await page.getByTestId("work-board-toggle").click();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-1")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-0")).toHaveCount(0);

  let refused = false;
  await page.route("**/api/bots/board?view=snapshot*", async (route) => {
    if (!route.request().url().includes("cursor=")) {
      await (refused ? route.continue() : route.abort());
      return;
    }
    const response = await route.fetch();
    refused = response.status() === 409;
    await route.fulfill({ response });
  });
  await createRun(page, botId, "wb-stale-new", "RUNNING");
  await expect(page.getByTestId("work-board-row-bot:wb-stale-new")).toHaveCount(0);
  await page.getByTestId("work-board-load-more").click();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-new")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-0")).toBeVisible();
  expect(refused).toBe(true);
});

for (const { name, width } of [
  { name: "phone", width: 390 },
  { name: "desktop", width: 1440 },
]) {
  test(`work board opens the bot of a run on ${name} width`, async ({ page }) => {
    const first = await createBot(page, `First ${name}`, `first-${name}`);
    const target = await createBot(page, `Target ${name}`, `target-${name}`);
    await createRun(page, first, `wb-first-${name}`, "RUNNING");
    await createRun(page, target, `wb-target-${name}`, "RUNNING");
    await page.setViewportSize({ width, height: 900 });
    await page.goto(`${server.url}/bots`);
    await page.getByTestId("work-board-toggle").click();
    await page
      .getByTestId(`work-board-row-bot:wb-target-${name}`)
      .getByRole("button", { name: "봇 보기" })
      .click();
    const thread = page.getByTestId("bot-thread-view");
    await expect(thread).toBeVisible();
    await expect(thread).toContainText(`Target ${name}`);
    await expect(thread).toBeInViewport();
    if (width === 390) await expect(page).toHaveURL(`${server.url}/bots/${target}`);
  });
}
