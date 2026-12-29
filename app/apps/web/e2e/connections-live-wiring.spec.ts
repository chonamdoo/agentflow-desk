import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("P1-05: live connections capabilities and external bots default state against real server", async ({
  page,
}) => {
  const server = await startE2eServer({ pinPath: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    expect(
      (await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} })).ok(),
    ).toBe(true);

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));

    const capabilitiesPromise = page.waitForResponse(
      (res) =>
        new URL(res.url()).pathname === "/api/connections/capabilities" &&
        res.request().method() === "GET",
    );

    await page.goto(`${server.url}/channels`);
    const capabilitiesRes = await capabilitiesPromise;
    expect(capabilitiesRes.status()).toBe(200);
    const capabilities = (await capabilitiesRes.json()) as {
      channels: Array<{
        id: string;
        canReceive: boolean;
        canDraft: boolean;
        canSendAfterApproval: boolean;
        supportsSmtp: boolean;
        readOnlyMode: boolean;
      }>;
      externalBots: {
        pairingSupported: boolean;
        optInDefaultOff: boolean;
        oneClickRevoke: boolean;
      };
    };

    expect(capabilities.externalBots.pairingSupported).toBe(false);
    expect(capabilities.externalBots.optInDefaultOff).toBe(true);
    expect(capabilities.externalBots.oneClickRevoke).toBe(true);

    const byId = new Map(capabilities.channels.map((item) => [item.id, item]));
    expect(byId.get("gmail")?.canDraft).toBe(true);
    expect(byId.get("slack")?.canDraft).toBe(true);
    expect(byId.get("threads")?.canDraft).toBe(false);
    expect(byId.get("imap")?.readOnlyMode).toBe(true);
    expect(byId.get("imap")?.supportsSmtp).toBe(false);
    expect(byId.get("x")?.canReceive).toBe(false);
    expect(byId.get("linkedin")?.canReceive).toBe(false);
    expect(byId.get("whatsapp")?.canReceive).toBe(true);

    await page.getByTestId("connections-channel-row-gmail").click();
    const detail = page.getByTestId("connections-channel-detail-panel");
    await expect(detail.getByTestId("gmail-approval-locked-switch")).toBeVisible();

    await page.getByTestId("connections-channel-row-threads").click();
    await expect(detail).toContainText("승인 후 게시");
    await expect(detail).not.toContainText("초안 작성");

    await page.getByTestId("connections-channel-row-imap_smtp").click();
    await expect(detail.getByTestId("imap-readonly-notice")).toBeVisible();

    await page.getByTestId("connections-channel-row-x").click();
    await expect(detail.getByTestId("channel-receive-unsupported-notice")).toBeVisible();
    await expect(detail).toContainText("메시지 수신 미지원");
    await expect(detail).not.toContainText("초안 작성");

    await page.getByTestId("connections-channel-row-linkedin").click();
    await expect(detail.getByTestId("channel-receive-unsupported-notice")).toBeVisible();
    await expect(detail).toContainText("메시지 수신 미지원");
    await expect(detail).not.toContainText("초안 작성");

    await page.getByTestId("connections-channel-row-whatsapp").click();
    await expect(detail.getByTestId("channel-receive-unsupported-notice")).toHaveCount(0);
    await expect(detail).toContainText("메시지 수신");

    const externalBotsPromise = page.waitForResponse(
      (res) =>
        new URL(res.url()).pathname === "/api/external-bots" && res.request().method() === "GET",
    );
    await page.getByTestId("connections-tab-external-bots").click();
    const externalBotsRes = await externalBotsPromise;
    expect(externalBotsRes.status()).toBe(403);
    const externalBotsBody = (await externalBotsRes.json()) as { error?: { code?: string } };
    expect(externalBotsBody.error?.code).toBe("feature_disabled");

    await expect(page.getByTestId("external-bots-disabled")).toBeVisible();
    await expect(page.getByTestId("external-bot-open-pairing-btn")).toBeDisabled();
  } finally {
    await server.stop();
  }
});
