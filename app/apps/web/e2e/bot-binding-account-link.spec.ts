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

test("editing the model of an account-linked binding saves and keeps the account link", async ({
  page,
}) => {
  await page.goto(server.launchUrl);
  const setup = await page.request.fetch(`${server.url}/api/setup/complete`, {
    method: "POST",
    headers: auth(),
    data: {},
  });
  expect(setup.status()).toBeLessThan(300);

  const account = await page.request.fetch(`${server.url}/api/provider-accounts`, {
    method: "POST",
    headers: auth(),
    data: {
      id: "acc-e2e-linked",
      label: "acc-e2e-linked",
      providerKind: "codex",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: "profiles/acc-e2e-linked",
      enabled: true,
    },
  });
  expect(account.status()).toBeLessThan(300);

  const bot = await page.request.fetch(`${server.url}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: "Binding Link Bot",
      slug: "binding-link-bot",
      role: "engineer",
      agentHarness: "claude",
      model: "offline-model",
      writeMode: "read_only",
    },
  });
  expect(bot.status()).toBe(201);
  const botId = ((await bot.json()) as { bot: { botId: string } }).bot.botId;

  const seeded = await page.request.fetch(`${server.url}/api/bots/provider-bindings/linked-codex`, {
    method: "PUT",
    headers: auth(),
    data: {
      harness: "codex",
      model: "gpt-6.2",
      authMode: "host_cli_login",
      accountId: "acc-e2e-linked",
    },
  });
  expect(seeded.status()).toBe(200);

  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const panel = page.getByTestId("bot-routing-panel");
  await panel.getByText("프로바이더 바인딩과 라우트 단계").click();
  await panel.getByText("linked-codex").click();
  await panel.getByTestId("binding-model-input").fill("gpt-6.3");
  await panel.getByTestId("binding-save-btn").click();

  await expect(panel.getByTestId("binding-form-notice")).toContainText("바인딩 저장됨");
  await expect(panel.getByTestId("binding-form-error")).toHaveCount(0);

  const listed = await page.request.fetch(`${server.url}/api/bots/provider-bindings`, {
    headers: auth(),
  });
  const bindings = ((await listed.json()) as { bindings: Record<string, unknown>[] }).bindings;
  const saved = bindings.find((item) => item.bindingId === "linked-codex");
  expect(saved?.model).toBe("gpt-6.3");
  expect(saved?.accountId).toBe("acc-e2e-linked");
});

test("binding form names providers as the server does and keeps the chosen one after a reload", async ({
  page,
}) => {
  await page.goto(server.launchUrl);
  const setup = await page.request.fetch(`${server.url}/api/setup/complete`, {
    method: "POST",
    headers: auth(),
    data: {},
  });
  expect(setup.status()).toBeLessThan(300);
  const snapshot = await page.request.fetch(`${server.url}/api/snapshot`, { headers: auth() });
  const { providers } = (await snapshot.json()) as {
    providers: { id: string; displayName: string }[];
  };
  expect(providers.length).toBeGreaterThan(0);

  const bot = await page.request.fetch(`${server.url}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: "Provider Name Bot",
      slug: "provider-name-bot",
      role: "engineer",
      writeMode: "read_only",
    },
  });
  expect(bot.status()).toBe(201);
  const botId = ((await bot.json()) as { bot: { botId: string } }).bot.botId;
  const openPanel = async () => {
    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("bot-routing-panel");
    await panel.getByText("프로바이더 바인딩과 라우트 단계").click();
    return panel;
  };

  let panel = await openPanel();
  const select = panel.getByTestId("binding-harness-select");
  for (const provider of providers) {
    await expect(
      select.getByRole("option", { name: provider.displayName, exact: true, includeHidden: true }),
    ).toHaveCount(1);
    await panel.getByTestId("binding-id-input").fill(`by-name-${provider.id}`);
    await select.selectOption({ label: provider.displayName });
    await panel.getByTestId("binding-model-input").fill("default");
    await panel.getByTestId("binding-save-btn").click();
    await expect(
      panel
        .getByTestId("bot-bindings-list")
        .getByText(`${provider.displayName} · default`, { exact: true }),
    ).toBeVisible();
  }

  panel = await openPanel();
  for (const provider of providers) {
    await expect(
      panel
        .getByTestId("bot-bindings-list")
        .getByText(`${provider.displayName} · default`, { exact: true }),
    ).toBeVisible();
  }
  await panel.screenshot({ path: test.info().outputPath("bindings.png") });
});
