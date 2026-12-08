import { expect, type Locator, type Page, test } from "@playwright/test";

const UNAVAILABLE_COPY =
  "이 프로바이더는 읽기 전용 실행을 지원하지 않아 이 봇의 1:1 대화를 시작할 수 없습니다. Claude나 Codex를 고르세요.";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

const auth = () => ({ authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` });

async function authenticate(page: Page) {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/setup/complete`, {
    method: "POST",
    headers: auth(),
    data: {},
  });
  expect(res.status()).toBeLessThan(300);
}

async function createBot(
  page: Page,
  name: string,
  harness: "claude" | "agy",
  writeMode: "read_only" | "workspace_write",
): Promise<string> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: name,
      slug: name.toLowerCase().replaceAll(" ", "-"),
      role: "engineer",
      agentHarness: harness,
      model: "offline-model",
      writeMode,
    },
  });
  expect(res.status()).toBe(201);
  return ((await res.json()) as { bot: { botId: string } }).bot.botId;
}

async function openPermissions(page: Page, botId: string): Promise<Locator> {
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await page.getByTestId("toggle-inspector-btn").click();
  await page.getByTestId("bot-inspector").getByRole("tab", { name: "확인 기준" }).click();
  const selector = page.getByTestId("bot-write-mode-selector");
  await expect(selector).toBeVisible();
  return selector;
}

async function box(locator: Locator) {
  const b = await locator.boundingBox();
  if (!b) throw new Error("no bounding box");
  return {
    x: Math.round(b.x),
    y: Math.round(b.y),
    w: Math.round(b.width),
    h: Math.round(b.height),
  };
}

test.beforeEach(async ({ page }) => {
  await authenticate(page);
});

test("AGY read-only bot shows the unavailable notice; Claude read-only bot shows none", async ({
  page,
}) => {
  const agyId = await createBot(page, "Scope Agy Ro", "agy", "read_only");
  const claudeId = await createBot(page, "Scope Claude Ro", "claude", "read_only");

  await openPermissions(page, agyId);
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveText(UNAVAILABLE_COPY);

  await openPermissions(page, claudeId);
  await expect(page.getByTestId("bot-write-mode-read_only")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveCount(0);
});

test("a bot switched to AGY shows the notice from the update response after a permission change", async ({
  page,
}) => {
  const botId = await createBot(page, "Scope Switched", "claude", "workspace_write");
  await openPermissions(page, botId);
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveCount(0);

  const switched = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/bots/${botId}`, {
    method: "PATCH",
    headers: auth(),
    data: { agentHarness: "agy" },
  });
  expect(switched.status()).toBe(200);

  await page.getByTestId("bot-write-mode-read_only").click();
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveText(UNAVAILABLE_COPY);
});

test("notice and selector layout at narrow and wide widths", async ({ page }, testInfo) => {
  const agyId = await createBot(page, "Scope Layout Agy", "agy", "read_only");
  const claudeId = await createBot(page, "Scope Layout Claude", "claude", "read_only");

  const rows: string[] = [];
  for (const [label, width, height] of [
    ["narrow", 390, 844],
    ["wide", 1440, 900],
  ] as const) {
    await page.setViewportSize({ width, height });

    const plainSelector = await openPermissions(page, claudeId);
    await expect(page.getByTestId("bot-write-scope-notice")).toHaveCount(0);
    const before = await box(plainSelector);

    const selector = await openPermissions(page, agyId);
    const notice = page.getByTestId("bot-write-scope-notice");
    await expect(notice).toBeVisible();
    const after = await box(selector);
    const noticeBox = await box(notice);
    const buttons = await box(page.getByTestId("bot-write-mode-read_only"));

    expect(noticeBox.x).toBeGreaterThanOrEqual(after.x);
    expect(noticeBox.x + noticeBox.w).toBeLessThanOrEqual(after.x + after.w);
    expect(noticeBox.y).toBeGreaterThanOrEqual(buttons.y + buttons.h);
    expect(noticeBox.y + noticeBox.h).toBeLessThanOrEqual(after.y + after.h);
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflow).toBeLessThanOrEqual(0);
    rows.push(
      `${label} ${width}px | selector before ${JSON.stringify(before)} | selector after ${JSON.stringify(after)} | notice ${JSON.stringify(noticeBox)}`,
    );
  }
  await testInfo.attach("layout-table", { body: rows.join("\n"), contentType: "text/plain" });
  console.log(rows.join("\n"));
});
