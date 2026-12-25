import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

const auth = () => ({ authorization: `Bearer ${server.token}` });

function dropChannelBinding(dbPath: string, botId: string) {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    db.prepare("DELETE FROM bot_channel_bindings WHERE bot_id = ?").run(botId);
  } finally {
    db.close();
  }
}

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

test("a removal that fails says so and shows what is really linked", async ({ page }) => {
  const dbPath = join(server.home, "agentflow.db");
  const api = (method: string, path: string, data?: unknown) =>
    page.request.fetch(`${server.url}${path}`, { method, headers: auth(), data });
  await page.goto(server.launchUrl);
  expect((await api("POST", "/api/setup/complete", {})).status()).toBeLessThan(300);
  const language = await api("PATCH", "/api/settings", { appearance: { language: "ko" } });
  expect(language.status()).toBe(200);
  const connector = "slack-removal-e2e";
  const created = await api("POST", "/api/connectors", {
    id: connector,
    kind: "slack",
    label: "Removal E2E Slack",
  });
  expect(created.status()).toBe(201);
  const bot = await api("POST", "/api/bots", {
    displayName: "Removal Bot",
    slug: "removal-bot",
    role: "engineer",
    writeMode: "read_only",
  });
  expect(bot.status()).toBe(201);
  const botId = ((await bot.json()) as { bot: { botId: string } }).bot.botId;
  const linked = await api("PUT", `/api/connectors/bots/${botId}/bindings/${connector}`, {
    mode: "owner_chat",
    ownerOnlyChat: true,
  });
  expect(linked.status()).toBe(200);

  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("toggle-inspector-btn").click();
  const section = page.getByTestId("bot-connector-bindings");
  const row = section.getByText(`${connector} · 대화와 답장 · 나만 말을 걸 수 있음`);
  await expect(row).toBeVisible();

  dropChannelBinding(dbPath, botId);
  await row.locator("..").getByRole("button").click();
  await expect(section.getByTestId("binding-error-banner")).toHaveText(
    "바인딩 삭제에 실패했습니다.",
  );
  await expect(row).toHaveCount(0);
});
