import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

test.beforeAll(async () => {
  server = await startE2eServer();
});

test.afterAll(async () => {
  await server.stop();
});

test.describe("Owner opt-in feature controls live E2E (#2371)", () => {
  test("toggles conversationQuote and lsp.directDownload against real server and preserves 390x844 layout", async ({
    page,
  }) => {
    await page.goto(server.launchUrl);
    await page.waitForLoadState("networkidle");

    const featureStatusPromise = page.waitForResponse(
      (res) =>
        res.url().includes("/api/settings/feature-status") &&
        res.request().method() === "GET" &&
        res.status() === 200,
    );
    await page.goto(`${server.url}/settings/general`);
    const initialStatusRes = await featureStatusPromise;
    expect(initialStatusRes.status()).toBe(200);
    const initialStatus = (await initialStatusRes.json()) as {
      lspDirectDownload: { requested: boolean; effective: boolean; source: string };
      claudeSubscriptionVerificationRequired: boolean;
    };
    expect(initialStatus.lspDirectDownload.requested).toBe(false);
    expect(initialStatus.lspDirectDownload.source).toBe("default");

    const section = page.getByTestId("settings-optin-general");
    await expect(section).toBeVisible();

    const quoteToggle = page.getByTestId("feature-toggle-sessions.conversationQuote");
    const quoteStatus = page.getByTestId("feature-status-sessions.conversationQuote");
    await expect(quoteToggle).toHaveAttribute("aria-checked", "false");

    const quoteOnPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    const quoteOnSnapshot = page.waitForResponse(
      (res) => res.url().endsWith("/api/snapshot") && res.request().method() === "GET",
    );
    await quoteToggle.click();
    expect((await quoteOnPatch).status()).toBe(200);
    const snapAfterQuoteOn = (await (await quoteOnSnapshot).json()) as {
      settings: { sessions: { conversationQuote?: boolean } };
      capabilities?: { items?: Record<string, { state: string; reason?: string }> };
    };
    expect(snapAfterQuoteOn.settings.sessions.conversationQuote).toBe(true);
    expect(snapAfterQuoteOn.capabilities?.items?.["sessions.conversation_quote"]?.state).toBe(
      "available",
    );
    await expect(quoteToggle).toHaveAttribute("aria-checked", "true");
    await expect(quoteStatus).toContainText(/Available|사용 가능/);

    const quoteOffPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    const quoteOffSnapshot = page.waitForResponse(
      (res) => res.url().endsWith("/api/snapshot") && res.request().method() === "GET",
    );
    await quoteToggle.click();
    expect((await quoteOffPatch).status()).toBe(200);
    const snapAfterQuoteOff = (await (await quoteOffSnapshot).json()) as {
      settings: { sessions: { conversationQuote?: boolean } };
      capabilities?: { items?: Record<string, { state: string; reason?: string }> };
    };
    expect(snapAfterQuoteOff.settings.sessions.conversationQuote).toBe(false);
    expect(snapAfterQuoteOff.capabilities?.items?.["sessions.conversation_quote"]?.state).toBe(
      "unavailable",
    );
    expect(snapAfterQuoteOff.capabilities?.items?.["sessions.conversation_quote"]?.reason).toBe(
      "disabled",
    );
    await expect(quoteToggle).toHaveAttribute("aria-checked", "false");

    const directToggle = page.getByTestId("feature-toggle-lsp.directDownload");
    await expect(directToggle).toHaveAttribute("aria-checked", "false");

    const directOnPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    const directOnStatus = page.waitForResponse(
      (res) =>
        res.url().includes("/api/settings/feature-status") && res.request().method() === "GET",
    );
    await directToggle.click();
    expect((await directOnPatch).status()).toBe(200);
    const statusAfterDirectOn = (await (await directOnStatus).json()) as {
      lspDirectDownload: { requested: boolean; source: string };
    };
    expect(statusAfterDirectOn.lspDirectDownload.requested).toBe(true);
    expect(statusAfterDirectOn.lspDirectDownload.source).toBe("settings");
    await expect(directToggle).toHaveAttribute("aria-checked", "true");

    const directOffPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    const directOffStatus = page.waitForResponse(
      (res) =>
        res.url().includes("/api/settings/feature-status") && res.request().method() === "GET",
    );
    await directToggle.click();
    expect((await directOffPatch).status()).toBe(200);
    const statusAfterDirectOff = (await (await directOffStatus).json()) as {
      lspDirectDownload: { requested: boolean; source: string };
    };
    expect(statusAfterDirectOff.lspDirectDownload.requested).toBe(false);
    expect(statusAfterDirectOff.lspDirectDownload.source).toBe("settings");
    await expect(directToggle).toHaveAttribute("aria-checked", "false");

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(section).toBeVisible();
    const layoutMetrics = await page.evaluate(() => {
      const el = document.querySelector('[data-testid="settings-optin-general"]');
      const rect = el?.getBoundingClientRect();
      return {
        docScrollWidth: document.documentElement.scrollWidth,
        docClientWidth: document.documentElement.clientWidth,
        sectionRight: rect?.right ?? 0,
        sectionLeft: rect?.left ?? 0,
      };
    });
    expect(layoutMetrics.docScrollWidth).toBeLessThanOrEqual(layoutMetrics.docClientWidth + 1);
    expect(layoutMetrics.sectionLeft).toBeGreaterThanOrEqual(0);
    expect(layoutMetrics.sectionRight).toBeLessThanOrEqual(391);
  });
});
