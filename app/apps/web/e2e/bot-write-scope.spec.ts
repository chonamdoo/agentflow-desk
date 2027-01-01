import { expect, type Locator, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const UNAVAILABLE_COPY =
  "이 프로바이더는 읽기 전용 실행을 지원하지 않아 이 봇의 1:1 대화를 시작할 수 없습니다. 읽기 전용을 지원하는 프로바이더를 고르세요.";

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

async function createBot(
  page: Page,
  name: string,
  harness: "claude" | "agy",
  writeMode: "read_only" | "workspace_write",
  extra: Record<string, unknown> = {},
): Promise<string> {
  const res = await page.request.fetch(`${server.url}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: name,
      slug: name.toLowerCase().replaceAll(" ", "-"),
      role: "engineer",
      agentHarness: harness,
      model: "offline-model",
      writeMode,
      ...extra,
    },
  });
  expect(res.status()).toBe(201);
  return ((await res.json()) as { bot: { botId: string } }).bot.botId;
}

async function openPermissions(page: Page, botId: string): Promise<Locator> {
  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  await page.getByTestId("bot-inspector").getByRole("tab", { name: "확인 기준" }).click();
  const selector = page.getByTestId("bot-write-mode-selector");
  await expect(selector).toBeVisible();
  await page.getByTestId("bot-inspector").evaluate(async (panel) => {
    await Promise.allSettled(panel.getAnimations().map((animation) => animation.finished));
    panel.scrollIntoView({ block: "start", behavior: "instant" });
  });
  return selector;
}

async function withReadOnlyProviders(page: Page, notice: string): Promise<string> {
  const res = await page.request.get(`${server.url}/api/snapshot`, { headers: auth() });
  const { providers } = (await res.json()) as {
    providers: { displayName: string; enabled: boolean; capabilities: { readOnly: boolean } }[];
  };
  const names = providers.filter((p) => p.enabled && p.capabilities.readOnly);
  expect(names.length).toBeGreaterThan(0);
  return `${notice} 지원하는 프로바이더: ${names.map((p) => p.displayName).join(", ")}`;
}

test("an AGY read-only bot shows the unavailable notice and a Claude read-only bot shows none", async ({
  page,
}) => {
  const agyId = await createBot(page, "Scope Agy Ro", "agy", "read_only");
  const claudeId = await createBot(page, "Scope Claude Ro", "claude", "read_only");

  await openPermissions(page, agyId);
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveText(
    await withReadOnlyProviders(page, UNAVAILABLE_COPY),
  );
  await expect(page.getByTestId("bot-write-scope-effective")).toContainText("사용할 수 없음");

  await openPermissions(page, claudeId);
  await expect(page.getByTestId("bot-write-scope-effective")).toContainText("읽기 전용");
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveCount(0);
});

test("the scope after a permission change comes from the update response", async ({ page }) => {
  const botId = await createBot(page, "Scope Switched", "claude", "workspace_write");
  await openPermissions(page, botId);
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveCount(0);

  await page.route("**/api/bots**", (route) =>
    route.request().method() === "GET" ? route.abort() : route.continue(),
  );

  const switched = await page.request.fetch(`${server.url}/api/bots/${botId}`, {
    method: "PATCH",
    headers: auth(),
    data: { agentHarness: "agy" },
  });
  expect(switched.status()).toBe(200);

  await page.getByTestId("bot-write-mode-read_only").click();
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveText(
    await withReadOnlyProviders(page, UNAVAILABLE_COPY),
  );
  await expect(page.getByTestId("bot-write-scope-effective")).toContainText("사용할 수 없음");
});
