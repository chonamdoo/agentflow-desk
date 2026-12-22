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
  test("verifies general + provider opt-in toggles, R-06 LSP installMode, R-07 device discovery fail-closed, refused write, and 390x844 layout against real server", async ({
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
      claudeForceLivePreflight: { requested: boolean; effective: boolean; source: string };
      claudeSubscriptionVerificationRequired: boolean;
    };
    expect(initialStatus.lspDirectDownload.requested).toBe(false);
    expect(initialStatus.lspDirectDownload.source).toBe("default");
    expect(initialStatus.claudeForceLivePreflight.requested).toBe(false);

    const section = page.getByTestId("settings-optin-general");
    await expect(section).toBeVisible();

    const quoteToggle = page.getByTestId("feature-toggle-sessions.conversationQuote");
    const quoteStatus = page.getByTestId("feature-status-sessions.conversationQuote");
    await expect(quoteToggle).toHaveAttribute("aria-checked", "false");

    const quoteOnPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await quoteToggle.click();
    expect((await quoteOnPatch).status()).toBe(200);
    await expect(quoteToggle).toHaveAttribute("aria-checked", "true");
    await expect(quoteStatus).toContainText(/Available|사용 가능/);

    const snapAfterQuoteOn = (await (
      await page.request.get(`${server.url}/api/snapshot`)
    ).json()) as {
      settings: { sessions: { conversationQuote?: boolean } };
      capabilities?: { items?: Record<string, { state: string; reason?: string }> };
    };
    expect(snapAfterQuoteOn.settings.sessions.conversationQuote).toBe(true);
    expect(snapAfterQuoteOn.capabilities?.items?.["sessions.conversation_quote"]?.state).toBe(
      "available",
    );

    const quoteOffPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await expect(quoteToggle).toBeEnabled();
    await quoteToggle.click();
    expect((await quoteOffPatch).status()).toBe(200);
    await expect(quoteToggle).toHaveAttribute("aria-checked", "false");

    const snapAfterQuoteOff = (await (
      await page.request.get(`${server.url}/api/snapshot`)
    ).json()) as {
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

    const lspToggle = page.getByTestId("feature-toggle-lsp.enabled");
    const bridgeToggle = page.getByTestId("feature-toggle-lsp.bridgeEnabled");
    await expect(lspToggle).toHaveAttribute("aria-checked", "false");
    await expect(bridgeToggle).toBeDisabled();

    const lspOnPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await expect(lspToggle).toBeEnabled();
    await lspToggle.click();
    expect((await lspOnPatch).status()).toBe(200);
    await expect(lspToggle).toHaveAttribute("aria-checked", "true");
    await expect(bridgeToggle).toBeEnabled();
    await expect(bridgeToggle).toHaveAttribute("aria-checked", "true");

    const lspStatusManualRes = await page.request.get(`${server.url}/api/lsp/status`);
    expect(lspStatusManualRes.status()).toBe(200);
    const lspStatusManual = (await lspStatusManualRes.json()) as {
      enabled: boolean;
      servers: {
        language: string;
        directInstallSupported: boolean;
        directDownloadEnabled?: boolean;
        installMode?: string;
        platformSupported?: boolean;
      }[];
    };
    expect(lspStatusManual.enabled).toBe(true);
    const directCapable = lspStatusManual.servers.find(
      (s) => s.directInstallSupported && s.platformSupported,
    );
    expect(directCapable).toBeDefined();
    expect(directCapable?.directDownloadEnabled).toBe(false);
    expect(directCapable?.installMode).toBe("manual");

    const directToggle = page.getByTestId("feature-toggle-lsp.directDownload");
    await expect(directToggle).toHaveAttribute("aria-checked", "false");
    await expect(directToggle).toBeEnabled();

    const directOnPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await directToggle.click();
    expect((await directOnPatch).status()).toBe(200);
    await expect(directToggle).toHaveAttribute("aria-checked", "true");

    const statusAfterDirectOn = (await (
      await page.request.get(`${server.url}/api/settings/feature-status`)
    ).json()) as {
      lspDirectDownload: { requested: boolean; effective: boolean; source: string };
    };
    expect(statusAfterDirectOn.lspDirectDownload.requested).toBe(true);
    expect(statusAfterDirectOn.lspDirectDownload.effective).toBe(true);
    expect(statusAfterDirectOn.lspDirectDownload.source).toBe("settings");

    const lspStatusDirectRes = await page.request.get(`${server.url}/api/lsp/status`);
    expect(lspStatusDirectRes.status()).toBe(200);
    const lspStatusDirect = (await lspStatusDirectRes.json()) as {
      servers: {
        language: string;
        directInstallSupported: boolean;
        directDownloadEnabled?: boolean;
        installMode?: string;
        platformSupported?: boolean;
      }[];
    };
    const directCapableAfter = lspStatusDirect.servers.find(
      (s) => s.language === directCapable?.language,
    );
    expect(directCapableAfter).toBeDefined();
    expect(directCapableAfter?.directDownloadEnabled).toBe(true);
    expect(directCapableAfter?.installMode).toBe("direct");

    const directOffPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await expect(directToggle).toBeEnabled();
    await directToggle.click();
    expect((await directOffPatch).status()).toBe(200);
    await expect(directToggle).toHaveAttribute("aria-checked", "false");

    const statusAfterDirectOff = (await (
      await page.request.get(`${server.url}/api/settings/feature-status`)
    ).json()) as {
      lspDirectDownload: { requested: boolean; source: string };
    };
    expect(statusAfterDirectOff.lspDirectDownload.requested).toBe(false);
    expect(statusAfterDirectOff.lspDirectDownload.source).toBe("settings");

    const lspOffPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await expect(lspToggle).toBeEnabled();
    await lspToggle.click();
    expect((await lspOffPatch).status()).toBe(200);
    await expect(lspToggle).toHaveAttribute("aria-checked", "false");
    await expect(bridgeToggle).toBeDisabled();

    const invalidPatchRes = await page.request.patch(`${server.url}/api/settings`, {
      data: { lsp: { enabled: "not-a-boolean" } },
    });
    expect(invalidPatchRes.status()).toBe(400);

    const deviceDiscoveryRes = await page.request.post(
      `${server.url}/api/personal-connections/device/discovery`,
      {
        data: {
          deviceId: "paired-device-1",
          botId: "bot-1",
          conversationId: "conv-1",
        },
      },
    );
    expect(deviceDiscoveryRes.status()).toBe(503);
    expect(deviceDiscoveryRes.headers()["cache-control"]).toContain("no-store");

    await page.goto(`${server.url}/settings/providers`);
    const providerSection = page.getByTestId("settings-optin-providers");
    await expect(providerSection).toBeVisible();
    const forcePreflightToggle = page.getByTestId(
      "feature-toggle-providers.claudeForceLivePreflight",
    );
    await expect(forcePreflightToggle).toHaveAttribute("aria-checked", "false");

    const preflightOnPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await forcePreflightToggle.click();
    expect((await preflightOnPatch).status()).toBe(200);
    await expect(forcePreflightToggle).toHaveAttribute("aria-checked", "true");

    const preflightStatusOn = (await (
      await page.request.get(`${server.url}/api/settings/feature-status`)
    ).json()) as {
      claudeForceLivePreflight: { requested: boolean; source: string };
    };
    expect(preflightStatusOn.claudeForceLivePreflight.requested).toBe(true);
    expect(preflightStatusOn.claudeForceLivePreflight.source).toBe("settings");

    const preflightOffPatch = page.waitForResponse(
      (res) => res.url().endsWith("/api/settings") && res.request().method() === "PATCH",
    );
    await expect(forcePreflightToggle).toBeEnabled();
    await forcePreflightToggle.click();
    expect((await preflightOffPatch).status()).toBe(200);
    await expect(forcePreflightToggle).toHaveAttribute("aria-checked", "false");

    await page.goto(`${server.url}/settings/general`);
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
