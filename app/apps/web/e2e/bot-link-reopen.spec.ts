import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const PREVIEW_PATH = "/api/bots/templates/link/preview";
const UNPINNED_URL = "https://github.com/octocat/Hello-World/blob/master/README";

test("rejected unpinned link is cleared when only the import panel is reopened (#2473)", async ({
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
    const installOrCreateRequests: string[] = [];
    let previewRequests = 0;
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (/^https?:$/.test(url.protocol) && url.origin !== appOrigin) {
        externalOrigins.push(url.origin);
      }
      if (request.method() !== "POST") return;
      if (url.pathname === PREVIEW_PATH) previewRequests += 1;
      if (url.pathname === "/api/bots" || url.pathname.startsWith("/api/bots/packs/")) {
        installOrCreateRequests.push(url.pathname);
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await page.getByTestId("open-templates-gallery-btn").click();
    const modal = page.getByTestId("bot-templates-modal");
    await expect(modal).toBeVisible();
    const openedModal = await modal.elementHandle();
    if (!openedModal) throw new Error("Missing bot templates modal");

    const toggle = modal.getByTestId("templates-from-link-toggle");
    const panel = modal.getByTestId("bot-import-panel");
    const urlInput = panel.getByLabel("링크 URL", { exact: true });
    const hashInput = panel.getByLabel("선택적 무결성 해시", { exact: true });
    const submit = panel.getByRole("button", { name: "안전 미리보기", exact: true });
    const error = panel.getByTestId("from-a-link-error");

    await toggle.click();
    await expect(panel).toBeVisible();
    await urlInput.fill(UNPINNED_URL);
    await expect(hashInput).toHaveValue("");
    const previewResponse = page.waitForResponse(
      (r) => r.request().method() === "POST" && new URL(r.url()).pathname === PREVIEW_PATH,
    );
    await submit.click();
    const rejected = await previewResponse;
    expect(rejected.request().postDataJSON()).toEqual({ url: UNPINNED_URL });
    expect(rejected.status()).toBe(400);
    const rejection = (await rejected.json()) as { code: string; messageKo: string };
    expect(rejection.code).toBe("unpinned_link_requires_sha256");
    expect(rejection.messageKo).toBeTruthy();
    await expect(error).toBeVisible();
    await expect(error).toHaveText(rejection.messageKo);

    await hashInput.fill("a".repeat(64));
    await expect(urlInput).toHaveValue(UNPINNED_URL);
    await expect(hashInput).toHaveValue("a".repeat(64));
    await expect(error).toBeVisible();

    await panel.getByRole("button", { name: "닫기", exact: true }).click();
    await expect(panel).toHaveCount(0);
    await expect(modal).toBeVisible();

    await toggle.click();
    await expect(panel).toBeVisible();
    expect(await openedModal.evaluate((node) => node.isConnected)).toBe(true);
    await expect(urlInput).toHaveValue("");
    await expect(hashInput).toHaveValue("");
    await expect(submit).toBeDisabled();
    await expect(panel.getByRole("alert")).toHaveCount(0);
    await expect(panel.getByTestId("import-authority-summary")).toHaveCount(0);
    await expect(panel.getByTestId("import-untrusted-prose")).toHaveCount(0);
    await expect(panel.getByTestId("import-approve-btn")).toHaveCount(0);

    expect(await listBotIds()).toEqual(botIdsBefore);
    expect(previewRequests).toBe(1);
    expect(installOrCreateRequests).toEqual([]);
    expect(externalOrigins).toEqual([]);
  } finally {
    await server.stop();
  }
});
