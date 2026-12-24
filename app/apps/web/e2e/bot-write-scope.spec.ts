import { type APIRequestContext, expect, type Locator, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const UNAVAILABLE_COPY =
  "이 프로바이더는 읽기 전용 실행을 지원하지 않아 이 봇의 1:1 대화를 시작할 수 없습니다. 읽기 전용을 지원하는 프로바이더를 고르세요.";
const READ_ONLY_MISMATCH_COPY = "이 봇의 1:1 대화는 설정과 달리 읽기 전용으로 동작합니다.";
const REPO_TREE_COPY =
  "프로젝트 저장소에 연결된 봇은 1:1 대화에서 읽기 전용으로 동작합니다. 저장소를 바꾸려면 코딩 작업으로 맡기세요.";
const UNAVAILABLE_REPO_TREE_COPY =
  "프로젝트 저장소에 연결된 봇은 1:1 대화를 읽기 전용으로만 실행하는데, 이 프로바이더는 읽기 전용 실행을 지원하지 않아 시작할 수 없습니다. 읽기 전용을 지원하는 프로바이더로 바꾸세요.";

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

test("a Claude workspace-write bot in deep-drill mode shows the read-only mismatch notice", async ({
  page,
}) => {
  const botId = await createBot(page, "Scope Deep Drill", "claude", "workspace_write", {
    executionMode: "rewrite_and_execute",
  });
  await openPermissions(page, botId);
  await expect(page.getByTestId("bot-write-mode-workspace_write")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(page.getByTestId("bot-write-scope-effective")).toContainText("읽기 전용");
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveText(READ_ONLY_MISMATCH_COPY);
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

async function createRepoProject(page: Page): Promise<string> {
  const res = await page.request.fetch(`${server.url}/api/projects`, {
    method: "POST",
    headers: auth(),
    data: { id: "proj-scope-repo", name: "proj-scope-repo", path: server.repo },
  });
  expect([201, 409]).toContain(res.status());
  return "proj-scope-repo";
}

test("a Claude workspace-write bot linked to a project repository shows the repo-tree read-only notice", async ({
  page,
}) => {
  const projectId = await createRepoProject(page);
  const botId = await createBot(page, "Scope Repo Claude", "claude", "workspace_write", {
    projectId,
  });
  await openPermissions(page, botId);
  await expect(page.getByTestId("bot-write-mode-workspace_write")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(page.getByTestId("bot-write-scope-effective")).toContainText("읽기 전용");
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveText(REPO_TREE_COPY);
});

test("an AGY workspace-write bot linked to a project repository shows the repo-tree unavailable notice", async ({
  page,
}) => {
  const projectId = await createRepoProject(page);
  const botId = await createBot(page, "Scope Repo Agy", "agy", "workspace_write", { projectId });
  await openPermissions(page, botId);
  await expect(page.getByTestId("bot-write-scope-effective")).toContainText("사용할 수 없음");
  await expect(page.getByTestId("bot-write-scope-notice")).toHaveText(
    await withReadOnlyProviders(page, UNAVAILABLE_REPO_TREE_COPY),
  );
});

interface Appearance {
  theme: "system" | "dark" | "light";
  language: "ko" | "en";
}

async function readAppearance(request: APIRequestContext): Promise<Appearance> {
  const res = await request.get(`${server.url}/api/settings`, { headers: auth() });
  expect(res.status()).toBe(200);
  return ((await res.json()) as { appearance: Appearance }).appearance;
}

async function saveTheme(request: APIRequestContext, theme: Appearance["theme"]): Promise<void> {
  const res = await request.patch(`${server.url}/api/settings`, {
    headers: auth(),
    data: { appearance: { theme } },
  });
  expect(res.status()).toBe(200);
}

for (const theme of ["dark", "light"] as const) {
  const osPreference = theme === "dark" ? "light" : "dark";

  test.describe(`saved ${theme} theme on a ${osPreference} OS`, () => {
    test.use({ colorScheme: osPreference });

    let prior: Appearance | undefined;

    test.beforeEach(async ({ request }) => {
      prior = undefined;
      prior = await readAppearance(request);
      await saveTheme(request, theme);
      expect(await readAppearance(request)).toEqual({ ...prior, theme });
    });

    test.afterEach(async ({ request }) => {
      if (!prior) return;
      await saveTheme(request, prior.theme);
      expect(await readAppearance(request)).toEqual(prior);
    });

    test(`notice and selector layout at narrow and wide widths (${theme})`, async ({
      page,
    }, testInfo) => {
      expect(
        await page.evaluate(() => matchMedia("(prefers-color-scheme: dark)").matches),
        "the OS preference is the opposite of the requested theme",
      ).toBe(osPreference === "dark");
      const agyId = await createBot(page, `Scope Layout Agy ${theme}`, "agy", "read_only");
      const claudeId = await createBot(page, `Scope Layout Claude ${theme}`, "claude", "read_only");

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
        await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*dark)/);
        await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
        const after = await box(selector);
        const noticeBox = await box(notice);
        const effective = await box(page.getByTestId("bot-write-scope-effective"));
        const buttons = await box(page.getByTestId("bot-write-mode-read_only"));
        const description = await box(
          selector.locator("p", { hasText: "파일을 읽고 분석·초안만 작성하며" }),
        );

        expect(noticeBox.h).toBeGreaterThanOrEqual(14);
        expect(noticeBox.x).toBeGreaterThanOrEqual(after.x);
        expect(noticeBox.x + noticeBox.w).toBeLessThanOrEqual(after.x + after.w);
        expect(effective.y).toBeGreaterThanOrEqual(description.y + description.h);
        expect(noticeBox.y).toBeGreaterThanOrEqual(effective.y + effective.h);
        expect(noticeBox.y).toBeGreaterThanOrEqual(buttons.y + buttons.h);
        expect(noticeBox.y + noticeBox.h).toBeLessThanOrEqual(after.y + after.h);
        expect(after.y).toBe(before.y);
        expect(after.w).toBe(before.w);
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        );
        expect(overflow).toBeLessThanOrEqual(0);
        rows.push(
          `${theme} ${label} ${width}px | selector before ${JSON.stringify(before)} | selector after ${JSON.stringify(after)} | effective ${JSON.stringify(effective)} | notice ${JSON.stringify(noticeBox)}`,
        );
      }
      await testInfo.attach("layout-table", { body: rows.join("\n"), contentType: "text/plain" });
    });
  });
}
