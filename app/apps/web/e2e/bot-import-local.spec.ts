import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const CREATE_OPTIONS_PATH = "/api/bots/create-options";
const MALFORMED_CREATE_OPTIONS = {
  kinds: ["primary", "specialist", "ephemeral"],
  autonomyLevels: [0, 1, 2, 3],
};
const TYPED_URL = "https://github.com/octocat/Hello-World/blob/master/README";

test("malformed local import options show a local alert and keep the import panel usable (#2493)", async ({
  page,
}) => {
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
    const externalOrigins: string[] = [];
    const importOrInstallRequests: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (/^https?:$/.test(url.protocol) && url.origin !== appOrigin) {
        externalOrigins.push(url.origin);
      }
      if (request.method() !== "POST") return;
      if (
        url.pathname === "/api/bots" ||
        url.pathname.startsWith("/api/bots/packs/") ||
        url.pathname.startsWith("/api/bots/import/")
      ) {
        importOrInstallRequests.push(url.pathname);
      }
    });

    await page.route(
      (url) => url.origin === appOrigin && url.pathname === CREATE_OPTIONS_PATH,
      async (route) => {
        if (route.request().method() !== "GET") {
          await route.fallback();
          return;
        }
        await route.fulfill({ status: 200, json: MALFORMED_CREATE_OPTIONS });
      },
    );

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

    const waitForCreateOptions = () =>
      page.waitForResponse((response) => {
        const url = new URL(response.url());
        return (
          response.request().method() === "GET" &&
          url.origin === appOrigin &&
          url.pathname === CREATE_OPTIONS_PATH
        );
      });
    const optionsResponse = waitForCreateOptions();
    await localTab.click();
    const options = await optionsResponse;
    expect(options.status()).toBe(200);
    expect(await options.json()).toEqual(MALFORMED_CREATE_OPTIONS);

    await expect(alert).toBeVisible();
    await expect(alert).toHaveText(/[가-힣]/);
    await expect(localTab).toHaveAttribute("aria-pressed", "true");
    await expect(panel.getByText(/감지된 로컬 봇.*없습니다/)).toHaveCount(0);
    await expect(panel.getByTestId("import-authority-summary")).toHaveCount(0);
    await expect(panel.getByTestId("import-untrusted-prose")).toHaveCount(0);
    await expect(panel.getByTestId("import-approve-btn")).toHaveCount(0);

    await linkTab.click();
    await expect(linkTab).toHaveAttribute("aria-pressed", "true");
    await expect(urlInput).toBeEditable();
    await urlInput.fill(TYPED_URL);
    await expect(urlInput).toHaveValue(TYPED_URL);
    await expect(panel.getByRole("button", { name: "안전 미리보기", exact: true })).toBeEnabled();
    await expect(panel.getByTestId("import-approve-btn")).toHaveCount(0);
    await expect(alert).toHaveCount(0);

    const retryResponse = waitForCreateOptions();
    await localTab.click();
    const retryOptions = await retryResponse;
    expect(retryOptions.status()).toBe(200);
    expect(await retryOptions.json()).toEqual(MALFORMED_CREATE_OPTIONS);
    await expect(alert).toBeVisible();
    await expect(alert).toHaveText(/[가-힣]/);
    await expect(localTab).toHaveAttribute("aria-pressed", "true");
    await expect(panel.getByTestId("import-approve-btn")).toHaveCount(0);

    expect(await listBotIds()).toEqual(botIdsBefore);
    expect(importOrInstallRequests).toEqual([]);
    expect(externalOrigins).toEqual([]);
  } finally {
    await server.stop();
  }
});
