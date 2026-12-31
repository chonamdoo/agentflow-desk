import { execFileSync } from "node:child_process";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

interface AnsweredBy {
  readonly source: string;
  readonly provider: string | null;
  readonly model: string | null;
}

let server: E2eServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

async function api<T>(page: Page, method: string, path: string, data?: unknown): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    ...(data === undefined ? {} : { data }),
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

test.beforeEach(async ({ page }) => {
  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete", {});
});

async function createBot(page: Page, name: string, extra: Record<string, unknown> = {}) {
  const { bot } = await api<{ bot: { botId: string } }>(page, "POST", "/bots", {
    displayName: name,
    slug: name.toLowerCase().replaceAll(" ", "-"),
    role: "engineer",
    writeMode: "workspace_write",
    ...extra,
  });
  return bot.botId;
}

const saveBinding = (page: Page, bindingId: string, body: Record<string, unknown>) =>
  api(page, "PUT", `/bots/provider-bindings/${bindingId}`, {
    model: "default",
    authMode: "host_cli_login",
    ...body,
  });

async function storedAnswer(page: Page, botId: string): Promise<AnsweredBy> {
  const { bot } = await api<{ bot: { answeredBy: AnsweredBy } }>(page, "GET", `/bots/${botId}`);
  return bot.answeredBy;
}

async function openPanel(page: Page, botId: string): Promise<Locator> {
  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const panel = page.getByTestId("bot-routing-panel");
  await panel.getByText("프로바이더 바인딩과 라우트 단계").click();
  await expect(panel.getByTestId("bot-answer-now")).toBeVisible();
  return panel;
}

const answerWith = (panel: Locator, bindingId: string) =>
  panel.getByRole("button", { name: `${bindingId} 바인딩으로 답하기`, exact: true });

const rowOf = (panel: Locator, bindingId: string) =>
  panel
    .getByTestId("bot-bindings-list")
    .locator("li")
    .filter({ has: panel.page().getByText(bindingId, { exact: true }) });

test("every registered provider answers for a bot once its binding is attached", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const { providers } = await api<{ providers: { id: string; displayName: string }[] }>(
    page,
    "GET",
    "/snapshot",
  );
  expect(providers.length).toBeGreaterThan(0);
  const botId = await createBot(page, "Answer Each Bot");
  expect((await storedAnswer(page, botId)).source).toBe("default");
  let panel = await openPanel(page, botId);

  for (const provider of providers) {
    const bindingId = `answer-${provider.id}`;
    await panel.getByTestId("binding-id-input").fill(bindingId);
    await panel.getByTestId("binding-harness-select").selectOption({ label: provider.displayName });
    await panel.getByTestId("binding-model-input").fill("default");
    await panel.getByTestId("binding-save-btn").click();
    await expect(rowOf(panel, bindingId)).toBeVisible();

    await answerWith(panel, bindingId).click();
    await page.getByTestId("bot-answer-confirm").click();
    await expect(panel.getByTestId("binding-answer-notice")).toHaveText(
      `이제 ${bindingId} 바인딩을 씁니다.`,
    );
    await expect(rowOf(panel, bindingId).getByTestId("binding-in-use")).toBeVisible();
    await expect(panel.getByTestId("bot-answer-now")).toContainText(`${provider.displayName} · `);
    expect(await storedAnswer(page, botId)).toMatchObject({
      source: "binding",
      provider: provider.id,
    });
  }

  panel = await openPanel(page, botId);
  const last = providers.at(-1);
  await expect(rowOf(panel, `answer-${last?.id}`).getByTestId("binding-in-use")).toBeVisible();
  await expect(panel.getByTestId("binding-in-use")).toHaveCount(1);
});

test("a read-only bot is told it could not answer before anything is saved", async ({ page }) => {
  await saveBinding(page, "no-read-only", { harness: "agy" });
  const botId = await createBot(page, "Read Only Bot", { writeMode: "read_only" });
  const before = await storedAnswer(page, botId);
  const panel = await openPanel(page, botId);

  await answerWith(panel, "no-read-only").click();
  const dialog = page.getByTestId("bot-answer-confirm-dialog");
  await expect(dialog.getByTestId("bot-answer-change")).toContainText(
    "바꾸면 이 봇은 답할 수 없습니다. 읽기 전용으로 실행하지 못하는 프로바이더입니다.",
  );
  await page.screenshot({ path: test.info().outputPath("read-only-warning.png") });
  await dialog.getByTestId("bot-answer-cancel").click();
  await expect(dialog).toHaveCount(0);
  expect(await storedAnswer(page, botId)).toEqual(before);
});

test("a bot keeps its own model until the owner confirms the binding", async ({ page }) => {
  await saveBinding(page, "after-own-model", { harness: "codex" });
  const botId = await createBot(page, "Own Model Bot", {
    agentHarness: "claude",
    model: "offline-model",
  });
  const panel = await openPanel(page, botId);
  await expect(panel.getByTestId("bot-answer-now")).toContainText("offline-model");
  await expect(panel.getByTestId("bot-answer-now")).toContainText("이 봇에 고른 모델입니다.");

  await answerWith(panel, "after-own-model").click();
  const dialog = page.getByTestId("bot-answer-confirm-dialog");
  await expect(dialog).toContainText("이 봇에 고른 모델은 지워집니다.");
  expect(await storedAnswer(page, botId)).toMatchObject({
    source: "bot_model",
    model: "offline-model",
  });
  await dialog.getByTestId("bot-answer-confirm").click();
  await expect(rowOf(panel, "after-own-model").getByTestId("binding-in-use")).toBeVisible();
  expect(await storedAnswer(page, botId)).toMatchObject({ source: "binding", provider: "codex" });
});

test("a binding that cannot answer is refused with its reason", async ({ page }) => {
  await saveBinding(page, "key-without-account", {
    harness: "codex",
    authMode: "vault_ref",
    vaultRef: "vault:e2e_key_without_account",
  });
  const botId = await createBot(page, "Refused Binding Bot");
  const before = await storedAnswer(page, botId);
  const panel = await openPanel(page, botId);

  await answerWith(panel, "key-without-account").click();
  await expect(panel.getByTestId("binding-answer-error")).toContainText(
    "보관함 키만으로는 대화에 답할 수 없습니다.",
  );
  await expect(page.getByTestId("bot-answer-confirm-dialog")).toHaveCount(0);
  expect(await storedAnswer(page, botId)).toEqual(before);
});

test("a bot is told that the account of its binding is off before and after the switch", async ({
  page,
}) => {
  await api(page, "POST", "/provider-accounts", {
    id: "acc-answer-off",
    providerKind: "codex",
    label: "Answer Off",
    authMode: "subscription_cli",
  });
  await saveBinding(page, "account-off", { harness: "codex", accountId: "acc-answer-off" });
  const botId = await createBot(page, "Account Off Bot");
  await api(page, "PATCH", "/provider-accounts/acc-answer-off", { enabled: false });
  const reason = "계정이 꺼졌거나 보관됐거나 없습니다.";
  let panel = await openPanel(page, botId);

  await answerWith(panel, "account-off").click();
  const dialog = page.getByTestId("bot-answer-confirm-dialog");
  await expect(dialog.getByTestId("bot-answer-change")).toContainText(
    `바꾸면 이 봇은 답할 수 없습니다. ${reason}`,
  );
  await dialog.getByTestId("bot-answer-confirm").click();
  await expect(rowOf(panel, "account-off").getByTestId("binding-in-use")).toBeVisible();

  panel = await openPanel(page, botId);
  await expect(panel.getByTestId("bot-answer-now").getByRole("alert")).toContainText(
    `지금은 답할 수 없습니다. ${reason}`,
  );
});

test("saving a shared binding names every bot whose model changes first", async ({ page }) => {
  await saveBinding(page, "shared-answer", { harness: "codex", model: "gpt-6.2" });
  const names = ["Shared One", "Shared Two"];
  const botIds: string[] = [];
  for (const name of names) {
    const botId = await createBot(page, name);
    await api(page, "PUT", `/bots/${botId}/binding`, {
      bindingId: "shared-answer",
      expectedBindingGeneration: 1,
    });
    botIds.push(botId);
  }
  const panel = await openPanel(page, botIds[0] ?? "");
  await panel.getByText("shared-answer", { exact: true }).click();
  await panel.getByTestId("binding-model-input").fill("gpt-6.3");

  await panel.getByTestId("binding-save-btn").click();
  const dialog = page.getByTestId("bot-answer-confirm-dialog");
  for (const name of names) {
    await expect(dialog.getByTestId("bot-answer-change").filter({ hasText: name })).toContainText(
      "gpt-6.3",
    );
  }
  await page.screenshot({ path: test.info().outputPath("shared-binding.png") });
  await dialog.getByTestId("bot-answer-cancel").click();
  await expect(dialog).toHaveCount(0);
  for (const botId of botIds) {
    expect((await storedAnswer(page, botId)).model).toBe("gpt-6.2");
  }

  await panel.getByTestId("binding-save-btn").click();
  await dialog.getByTestId("bot-answer-confirm").click();
  await expect(panel.getByTestId("binding-form-notice")).toContainText("바인딩 저장됨");
  await expect(panel.getByTestId("bot-answer-now")).toContainText("gpt-6.3");
  for (const botId of botIds) {
    expect((await storedAnswer(page, botId)).model).toBe("gpt-6.3");
  }
});

test("a device limited to one project is told why it cannot change a shared binding", async ({
  page,
  browser,
}) => {
  const other = test.info().outputPath("other-project");
  execFileSync("git", ["init", "-q", other]);
  const who = ["-c", "user.name=E2E", "-c", "user.email=e2e@example.invalid"];
  execFileSync("git", ["-C", other, ...who, "commit", "--allow-empty", "-qm", "init"]);
  const addProject = async (path: string) => {
    const source = { type: "local", path };
    const added = await api<{ project: { id: string } }>(page, "POST", "/projects", { source });
    return added.project.id;
  };
  const mine = await addProject(server.repo);
  const theirs = await addProject(other);
  await saveBinding(page, "shared-far", { harness: "codex" });
  const botIds: string[] = [];
  for (const [name, projectId] of [
    ["Near Bot", mine],
    ["Far Bot", theirs],
  ] as const) {
    const botId = await createBot(page, name, { projectId });
    await api(page, "PUT", `/bots/${botId}/binding`, {
      bindingId: "shared-far",
      expectedBindingGeneration: 1,
    });
    botIds.push(botId);
  }
  const scope = "mobile:standard";
  const { code, environmentId } = await api<{ code: string; environmentId: string }>(
    page,
    "POST",
    "/network/mobile-pair",
    { scope, allowLoopback: true, projectIds: [mine] },
  );
  const { sessionToken, boundHost } = await api<{ sessionToken: string; boundHost: string }>(
    page,
    "POST",
    "/auth/pair/exchange",
    { code, deviceName: "Phone", scope, env: environmentId },
  );
  const context = await browser.newContext({
    extraHTTPHeaders: { authorization: `Bearer ${sessionToken}` },
  });
  try {
    const device = await context.newPage();
    await device.goto(`http://${boundHost}/bots/${botIds[0]}`);
    await device.getByTestId("ambient-actions").click();
    await device.getByTestId("toggle-inspector-btn").click();
    const panel = device.getByTestId("bot-routing-panel");
    await panel.getByText("프로바이더 바인딩과 라우트 단계").click();
    await panel.getByText("shared-far", { exact: true }).click();
    await panel.getByTestId("binding-save-btn").click();
    await expect(panel.getByTestId("binding-form-error")).toHaveText(
      "다른 프로젝트의 봇도 쓰는 연결이라 이 기기에서는 바꿀 수 없어요. 서버가 있는 컴퓨터에서 바꿔 주세요.",
    );
  } finally {
    await context.close();
  }
});
