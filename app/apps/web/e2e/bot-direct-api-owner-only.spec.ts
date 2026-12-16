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
  await page.getByTestId("toggle-inspector-btn").click();
  const section = page.getByTestId("bot-connector-bindings");
  await expect(section).toBeVisible();
  await expect(section.getByTestId("binding-connector-select")).toHaveValue(CONNECTOR);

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
    "직접 API를 쓰는 봇은 소유자 전용 대화를 끌 수 없습니다.",
  );

  const listed = await page.request.fetch(`${server.url}/api/connectors/bots/${botId}/bindings`, {
    headers: auth(),
  });
  expect(listed.status()).toBe(200);
  expect(((await listed.json()) as { bindings: unknown[] }).bindings).toEqual([]);
  expect(channelBindingRows(dbPath, botId)).toBe(0);
});

function corruptSubagentConfig(dbPath: string, botId: string) {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    db.prepare("UPDATE desk_flags SET value = '{not json' WHERE key = ?").run(
      `bot_subagent_config:${botId}`,
    );
  } finally {
    db.close();
  }
}

function providerAccountExists(dbPath: string, accountId: string): boolean {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const row = db
      .prepare("SELECT COUNT(*) AS n FROM provider_accounts WHERE id = ?")
      .get(accountId) as { n: number };
    return Number(row.n) > 0;
  } finally {
    db.close();
  }
}

test("corrupt bot_subagent_config surfaces offending botId on account rejection and shows corrupt status in bot UI", async ({
  page,
}) => {
  const dbPath = join(server.home, "agentflow.db");
  await page.goto(server.launchUrl);

  const apiAccount = await page.request.fetch(`${server.url}/api/provider-accounts`, {
    method: "POST",
    headers: auth(),
    data: {
      id: "acc-api-corrupt-e2e",
      providerKind: "codex",
      label: "API E2E",
      authMode: "api_key",
      vaultSecretRef: "vault:openai_api_key",
    },
  });
  expect(apiAccount.status()).toBe(201);

  const apiBinding = await page.request.fetch(
    `${server.url}/api/bots/provider-bindings/bind-api-corrupt-e2e`,
    {
      method: "PUT",
      headers: auth(),
      data: {
        harness: "codex",
        model: "gpt-6.2",
        authMode: "vault_ref",
        vaultRef: "vault:openai_api_key",
        accountId: "acc-api-corrupt-e2e",
      },
    },
  );
  expect(apiBinding.status()).toBe(200);

  const botRes = await page.request.fetch(`${server.url}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: "Corrupt Subagent Bot",
      slug: "corrupt-subagent-bot",
      role: "engineer",
      bindingId: "bind-api-corrupt-e2e",
      agentHarness: "codex",
      accountId: "acc-api-corrupt-e2e",
      subagentConfig: { mode: "off" },
      writeMode: "read_only",
    },
  });
  expect(botRes.status()).toBe(201);
  const created = (await botRes.json()) as { bot: { botId: string } };
  const botId = created.bot.botId;

  const openBinding = await page.request.fetch(
    `${server.url}/api/connectors/bots/${botId}/bindings/${CONNECTOR}`,
    {
      method: "PUT",
      headers: auth(),
      data: { mode: "owner_chat", ownerOnlyChat: false },
    },
  );
  expect(openBinding.status()).toBe(200);

  corruptSubagentConfig(dbPath, botId);

  const blocked = await page.request.fetch(`${server.url}/api/provider-accounts`, {
    method: "POST",
    headers: auth(),
    data: {
      id: "acc-sub-blocked-e2e",
      providerKind: "codex",
      label: "Blocked Sub E2E",
      authMode: "subscription_cli",
    },
  });
  expect(blocked.status()).toBe(403);
  const errBody = (await blocked.json()) as {
    error: { code: string; message: string; botId?: string };
  };
  expect(errBody.error.code).toBe("subscription_owner_only_required");
  expect(errBody.error.botId).toBe(botId);
  expect(errBody.error.message).toContain(botId);
  expect(providerAccountExists(dbPath, "acc-sub-blocked-e2e")).toBe(false);

  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("toggle-inspector-btn").click();

  const banner = page.getByTestId("bot-subagent-config-corrupt-banner");
  await expect(banner).toBeVisible();
  await expect(banner).toContainText("서브에이전트 설정 손상");

  const drawer = page.getByTestId("diagnostics-drawer");
  await drawer.locator("summary").click();
  await expect(drawer.getByTestId("diagnostics-subagent-config-status")).toHaveText(
    "corrupt (owner-only closed)",
  );
});
