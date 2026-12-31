import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

const auth = () => ({ authorization: `Bearer ${server.token}` });

const DIRECT_ACCOUNT = "acc-direct-e2e";
const CONNECTOR = "slack-direct-e2e";

function seedDirectApiAccount(dbPath: string) {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const now = new Date().toISOString();
    db.prepare(
      `INSERT INTO provider_accounts (
         id, provider_kind, label, auth_mode, profile_isolation, vault_secret_ref,
         enabled, priority, created_at, updated_at
       ) VALUES (?, 'openai-responses', 'Direct E2E', 'api_key', 'host_default', ?, 1, 0, ?, ?)`,
    ).run(DIRECT_ACCOUNT, `vault:provider.${DIRECT_ACCOUNT}.apiKey`, now, now);
  } finally {
    db.close();
  }
}

function channelBindingRows(dbPath: string, botId: string): number {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const row = db
      .prepare("SELECT COUNT(*) AS n FROM bot_channel_bindings WHERE bot_id = ?")
      .get(botId) as { n: number };
    return Number(row.n);
  } finally {
    db.close();
  }
}

function openChannelBinding(dbPath: string, botId: string) {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    db.prepare("UPDATE bot_channel_bindings SET owner_only_chat = 0 WHERE bot_id = ?").run(botId);
  } finally {
    db.close();
  }
}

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

test("saving an open channel binding for a bot on a direct API account is refused with the direct API notice", async ({
  page,
}) => {
  const dbPath = join(server.home, "agentflow.db");
  await page.goto(server.launchUrl);
  const setup = await page.request.fetch(`${server.url}/api/setup/complete`, {
    method: "POST",
    headers: auth(),
    data: {},
  });
  expect(setup.status()).toBeLessThan(300);
  const language = await page.request.fetch(`${server.url}/api/settings`, {
    method: "PATCH",
    headers: auth(),
    data: { appearance: { language: "ko" } },
  });
  expect(language.status()).toBe(200);

  const connector = await page.request.fetch(`${server.url}/api/connectors`, {
    method: "POST",
    headers: auth(),
    data: { id: CONNECTOR, kind: "slack", label: "Direct E2E Slack" },
  });
  expect(connector.status()).toBe(201);

  seedDirectApiAccount(dbPath);

  const binding = await page.request.fetch(
    `${server.url}/api/bots/provider-bindings/bind-direct-e2e`,
    {
      method: "PUT",
      headers: auth(),
      data: {
        harness: "codex",
        model: "gpt-6.2",
        authMode: "vault_ref",
        vaultRef: `vault:provider.${DIRECT_ACCOUNT}.apiKey`,
        accountId: DIRECT_ACCOUNT,
      },
    },
  );
  expect(binding.status()).toBe(200);

  const bot = await page.request.fetch(`${server.url}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: "Direct API Bot",
      slug: "direct-api-bot",
      role: "engineer",
      agentHarness: "codex",
      bindingId: "bind-direct-e2e",
      writeMode: "read_only",
    },
  });
  expect(bot.status()).toBe(201);
  const created = (await bot.json()) as { bot: { botId: string; bindingId: string } };
  const botId = created.bot.botId;
  expect(created.bot.bindingId).toBe("bind-direct-e2e");

  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const section = page.getByTestId("bot-connector-bindings");
  await expect(section).toBeVisible();
  await expect(section.getByTestId("binding-connector-select")).toHaveValue(CONNECTOR);

  await expect(
    section.getByTestId("binding-mode-select").locator('option[value="owner_chat"]'),
  ).toHaveText("대화와 답장");
  await expect(section.getByLabel("나만 말을 걸 수 있게")).toBeChecked();

  const toggle = section.getByTestId("binding-owner-only-toggle");
  await expect(toggle).toBeChecked();
  await toggle.uncheck();

  const putResponse = page.waitForResponse(
    (res) =>
      res.url().endsWith(`/api/connectors/bots/${botId}/bindings/${CONNECTOR}`) &&
      res.request().method() === "PUT",
  );
  await section.getByTestId("binding-save-btn").click();
  const refused = await putResponse;
  expect(refused.status()).toBe(403);
  const body = (await refused.json()) as { error: { code: string; botId?: string } };
  expect(body.error.code).toBe("direct_api_owner_only_chat_required");
  expect(body.error.botId).toBe(botId);

  await expect(section.getByTestId("binding-error-banner")).toHaveText(
    "직접 API를 쓰는 봇은 “나만 말을 걸 수 있게”를 끌 수 없습니다.",
  );

  const listed = await page.request.fetch(`${server.url}/api/connectors/bots/${botId}/bindings`, {
    headers: auth(),
  });
  expect(listed.status()).toBe(200);
  expect(((await listed.json()) as { bindings: unknown[] }).bindings).toEqual([]);
  expect(channelBindingRows(dbPath, botId)).toBe(0);

  await toggle.check();
  await section.getByTestId("binding-mode-select").selectOption("owner_chat");
  await section.getByTestId("binding-save-btn").click();
  await expect(
    section.getByText(`${CONNECTOR} · 대화와 답장 · 나만 말을 걸 수 있음`),
  ).toBeVisible();

  openChannelBinding(dbPath, botId);
  await page.reload();
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  await expect(
    section.getByText(`${CONNECTOR} · 대화와 답장 · 다른 사람도 말을 걸 수 있음`),
  ).toBeVisible();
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
  await page.getByTestId("ambient-actions").click();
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
