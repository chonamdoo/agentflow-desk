import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
const auth = () => ({ authorization: `Bearer ${server.token}` });

test.beforeAll(async () => {
  server = await startE2eServer();
});

test.afterAll(async () => {
  await server?.stop();
});

test("opens the bot create modal when crypto.randomUUID is missing", async ({ page }) => {
  const pageErrors: Error[] = [];
  page.on("pageerror", (error) => {
    pageErrors.push(error);
  });
  await page.addInitScript(() => {
    Object.defineProperty(window.crypto, "randomUUID", {
      value: undefined,
      configurable: true,
    });
  });
  await page.goto(server.launchUrl);
  const setupRes = await page.request.post(`${server.url}/api/setup/complete`, {
    headers: auth(),
    data: {},
  });
  expect(setupRes.status()).toBeLessThan(300);
  await page.goto(`${server.url}/bots`);
  await page.getByTestId("open-create-bot-btn").click();
  await expect(page.getByTestId("bot-create-modal")).toBeVisible();
  expect(pageErrors).toEqual([]);
});
