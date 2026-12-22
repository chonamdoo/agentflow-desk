import { BotCreateOptionsSchema } from "@codeden/contracts";
import { expect, type Locator, type Request, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const CREATE_OPTIONS_PATH = "/api/bots/create-options";
const LOAD_ERROR = "로컬 봇 후보를 확인하지 못했습니다. 로컬 환경 탭을 다시 눌러 주세요.";
const LOADING_HINT = "로컬 봇을 확인하는 중입니다...";
const EMPTY_HINT = "감지된 로컬 봇 디렉터리가 없습니다.";
const TYPED_URL = "https://github.com/octocat/Hello-World/blob/master/README";

const LocalImportOptionsSchema = BotCreateOptionsSchema.pick({ importCandidates: true }).strip();

function detectedButtonNames(body: unknown): readonly string[] | null {
  if (typeof body !== "object" || body === null || !("importCandidates" in body)) return null;
  const parsed = LocalImportOptionsSchema.safeParse(body);
  if (!parsed.success) return null;
  const detected = parsed.data.importCandidates.filter((candidate) => candidate.detected);
  return detected.map((candidate) => `${candidate.label} 안전 미리보기`);
}

async function expectLocalState(panel: Locator, buttonNames: readonly string[] | null) {
  const localTab = panel.getByTestId("import-source-local-tab");
  const section = panel.getByTestId("local-import-sources");
  const alert = panel.getByRole("alert");
  const emptyHint = section.getByText(EMPTY_HINT, { exact: true });
  const candidateButtons = section.getByRole("button");

  await expect(localTab).toHaveAttribute("aria-pressed", "true");
  await expect(section).toBeVisible();
  await expect(section.getByText(LOADING_HINT, { exact: true })).toHaveCount(0);

  if (buttonNames === null) {
    await expect(alert).toBeVisible();
    await expect(alert).toHaveText(LOAD_ERROR);
    await expect(emptyHint).toHaveCount(0);
    await expect(candidateButtons).toHaveCount(0);
  } else {
    await expect(candidateButtons).toHaveCount(buttonNames.length);
    for (const [index, name] of buttonNames.entries()) {
      await expect(candidateButtons.nth(index)).toHaveText(name);
    }
    await expect(emptyHint).toHaveCount(buttonNames.length === 0 ? 1 : 0);
    await expect(alert).toHaveCount(0);
  }

  await expect(panel.getByTestId("import-authority-summary")).toHaveCount(0);
  await expect(panel.getByTestId("import-untrusted-prose")).toHaveCount(0);
  await expect(panel.getByTestId("import-approve-btn")).toHaveCount(0);
}

test("real local import options keep the panel usable (#2493)", async ({ page }, testInfo) => {
  test.setTimeout(90_000);
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api`;
    const setup = await page.request.post(`${api}/setup/complete`, { headers, data: {} });
    expect(setup.ok()).toBe(true);

    const listBotIds = async () => {
      const response = await page.request.get(`${api}/bots`, { headers });
      expect(response.ok()).toBe(true);
      const body = (await response.json()) as { bots: Array<{ botId: string }> };
      return body.bots.map((bot) => bot.botId).sort();
    };
    const botIdsBefore = await listBotIds();

    const appOrigin = new URL(server.url).origin;
    const isCreateOptionsRequest = (request: Request) => {
      const url = new URL(request.url());
      return (
        request.method() === "GET" &&
        url.origin === appOrigin &&
        url.pathname === CREATE_OPTIONS_PATH
      );
    };
    const externalOrigins: string[] = [];
    const importOrInstallRequests: string[] = [];
    let createOptionsRequestCount = 0;
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (/^https?:$/.test(url.protocol) && url.origin !== appOrigin) {
        externalOrigins.push(url.origin);
      }
      if (isCreateOptionsRequest(request)) createOptionsRequestCount += 1;
      if (["GET", "HEAD", "OPTIONS"].includes(request.method())) return;
      if (
        url.pathname === "/api/bots" ||
        url.pathname.startsWith("/api/bots/packs/") ||
        url.pathname.startsWith("/api/bots/import/") ||
        url.pathname.startsWith("/api/bots/templates/link/")
      ) {
        importOrInstallRequests.push(`${request.method()} ${url.pathname}`);
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await page.getByTestId("open-templates-gallery-btn").click();
    const modal = page.getByTestId("bot-templates-modal");
    await expect(modal).toBeVisible();

    const panel = modal.getByTestId("bot-import-panel");
    const linkTab = panel.getByTestId("import-source-link-tab");
    const localTab = panel.getByTestId("import-source-local-tab");
    const urlInput = panel.getByLabel("링크 URL", { exact: true });
    const alert = panel.getByRole("alert");

    await modal.getByTestId("templates-from-link-toggle").click();
    await expect(panel).toBeVisible();
    await expect(alert).toHaveCount(0);

    const openLocalTabWithRequest = async () => {
      const optionsRequest = page.waitForRequest(isCreateOptionsRequest);
      await localTab.click();
      const response = await (await optionsRequest).response();
      if (!response) throw new Error(`${CREATE_OPTIONS_PATH} returned no response`);
      expect(response.status()).toBe(200);
      return detectedButtonNames(await response.json());
    };

    const firstButtonNames = await openLocalTabWithRequest();
    await expectLocalState(panel, firstButtonNames);
    if (firstButtonNames === null) {
      await panel.screenshot({ path: testInfo.outputPath("local-import-error.png") });
    }

    await linkTab.click();
    await expect(linkTab).toHaveAttribute("aria-pressed", "true");
    await expect(urlInput).toBeEditable();
    await urlInput.fill(TYPED_URL);
    await expect(urlInput).toHaveValue(TYPED_URL);
    await expect(panel.getByRole("button", { name: "안전 미리보기", exact: true })).toBeEnabled();
    await expect(panel.getByTestId("import-approve-btn")).toHaveCount(0);
    await expect(alert).toHaveCount(0);

    if (firstButtonNames === null) {
      const retryButtonNames = await openLocalTabWithRequest();
      await expectLocalState(panel, retryButtonNames);
    } else {
      const requestCountBeforeReentry = createOptionsRequestCount;
      await localTab.click();
      await expectLocalState(panel, firstButtonNames);
      expect(createOptionsRequestCount).toBe(requestCountBeforeReentry);
    }

    await linkTab.click();
    await expect(urlInput).toHaveValue(TYPED_URL);
    await expect(alert).toHaveCount(0);

    expect(await listBotIds()).toEqual(botIdsBefore);
    expect(importOrInstallRequests).toEqual([]);
    expect(externalOrigins).toEqual([]);
  } finally {
    await server.stop();
  }
});
