import { expect, test } from "@playwright/test";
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

test("work board collapsible panel shows a created bot run and persists after reload", async ({
  page,
}) => {
  const botRes = await page.request.fetch(`${server.url}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: "Work Board Bot",
      slug: "work-board-bot",
      role: "researcher",
      agentHarness: "claude",
      model: "offline-model",
    },
  });
  expect(botRes.status()).toBe(201);
  const botId = ((await botRes.json()) as { bot: { botId: string } }).bot.botId;

  const runRes = await page.request.fetch(`${server.url}/api/bots/${botId}/runs`, {
    method: "POST",
    headers: auth(),
    data: {
      runId: "wb-e2e-run-1",
      domain: "custom",
      state: "RUNNING",
    },
  });
  expect(runRes.status()).toBe(201);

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
