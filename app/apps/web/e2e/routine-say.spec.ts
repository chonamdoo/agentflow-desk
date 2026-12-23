import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

test.use({ locale: "ko-KR", timezoneId: "Asia/Seoul", viewport: { width: 1440, height: 1000 } });
test.setTimeout(120_000);

let server: E2eServer;

test.beforeEach(async () => {
  server = await startE2eServer();
  await call("POST", "/setup/complete", {});
  await call("PATCH", "/settings", { appearance: { language: "ko" } });
  await call("POST", "/bots", {
    botId: "helper",
    slug: "helper",
    displayName: "helper",
    role: "assistant",
  });
});

test.afterEach(async () => {
  await server?.stop();
});

async function call(method: string, path: string, body?: unknown) {
  const res = await fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const text = await res.text();
  expect(res.ok, `${method} ${path} ${res.status} ${text}`).toBe(true);
  return JSON.parse(text);
}

async function openCreator(page: Page) {
  await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
  await page.goto(`${server.url}/bots/helper`);
  await page.getByLabel("운영 상태 더보기").click();
  await page.getByTestId("toggle-inspector-btn").click();
  await page.getByTestId("inspector-disclosure-routines").locator("summary").click();
  await page.getByTestId("routine-create-btn").click();
}

const routines = async () => (await call("GET", "/bots/helper/routines")).routines;

test("a sentence fills the schedule, and the added schedule survives a restart", async ({
  page,
}) => {
  await openCreator(page);
  await page.getByTestId("routine-say-input").fill("평일 오전 9시 30분 딥드릴로 PR 요약");
  await page.getByTestId("routine-say-fill").click();
  await expect(page.getByTestId("routine-say-filled")).toContainText("모델을 두 번 써요");
  await expect(page.getByTestId("routine-mode-select")).toHaveValue("weekly");
  await expect(page.getByTestId("routine-next-runs-preview")).toContainText("30 9 * * 1,2,3,4,5");
  expect(await routines()).toHaveLength(0);

  await page.getByTestId("routine-save-btn").click();
  await expect(page.getByTestId("routine-creator-panel")).toBeHidden();
  await server.restart();
  const saved = await routines();
  expect(saved).toHaveLength(1);
  expect(saved[0].title).toContain("PR 요약");
  const { dryRun } = await call(
    "POST",
    `/bots/helper/routines/${encodeURIComponent(saved[0].routineId)}/run`,
    { dryRun: true },
  );
  expect(dryRun).toMatchObject({
    cron: "30 9 * * 1,2,3,4,5",
    timezone: "Asia/Seoul",
    deepDrill: true,
    paused: true,
  });
});

test("a one-time wish is refused instead of becoming a daily repeat", async ({ page }) => {
  await openCreator(page);
  await page.getByTestId("routine-say-input").fill("10분 뒤에 서버 점검");
  await page.getByTestId("routine-say-input").press("Enter");
  await expect(page.getByTestId("routine-say-error")).toContainText("한 번만 하는 예약");
  await expect(page.getByTestId("routine-say-filled")).toBeHidden();
  expect(await routines()).toHaveLength(0);
});
