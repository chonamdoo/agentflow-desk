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

test("external bot open room navigates to accessible room, blocks missing and archived rooms, and sends zero writes", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (_base, env) => ({
      ...env,
      AFDESK_EXTERNAL_PAIRED_BOTS: "1",
    }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    expect(
      (await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} })).ok(),
    ).toBe(true);

    const openRoomRes = await page.request.post(`${server.url}/api/bots/rooms`, {
      headers,
      data: { roomId: "room-ext-open", name: "외부 봇 열린 대화", autoRun: false },
    });
    expect(openRoomRes.status()).toBeLessThan(300);

    const archivedRoomRes = await page.request.post(`${server.url}/api/bots/rooms`, {
      headers,
      data: { roomId: "room-ext-archived", name: "끝난 대화", autoRun: false },
    });
    expect(archivedRoomRes.status()).toBeLessThan(300);
    const archiveRes = await page.request.post(
      `${server.url}/api/bots/rooms/room-ext-archived/archive`,
      { headers, data: {} },
    );
    expect(archiveRes.ok()).toBe(true);

    const sameRoom1Res = await page.request.post(`${server.url}/api/bots/rooms`, {
      headers,
      data: { roomId: "room-same-1", name: "디자인 회의", autoRun: false },
    });
    expect(sameRoom1Res.status()).toBeLessThan(300);
    const sameRoom2Res = await page.request.post(`${server.url}/api/bots/rooms`, {
      headers,
      data: { roomId: "room-same-2", name: "디자인 회의", autoRun: false },
    });
    expect(sameRoom2Res.status()).toBeLessThan(300);

    const mintRes = await page.request.post(`${server.url}/api/external-bots/pairing-codes`, {
      headers,
      data: {
        allowedRoomIds: [
          "room-ext-missing",
          "room-ext-archived",
          "room-same-1",
          "room-same-2",
          "room-ext-open",
          "room-ext-open",
        ],
      },
    });
    expect(mintRes.status()).toBe(201);
    const minted = (await mintRes.json()) as { code: string };

    const pairRes = await page.request.post(`${server.url}/api/external-bots/pair`, {
      headers,
      data: {
        grantType: "urn:nara:bot-pairing",
        code: minted.code,
        botId: "muse-e2e",
        displayName: "뮤즈 E2E",
        role: "보조",
        providerId: "muse_ai",
      },
    });
    expect(pairRes.ok()).toBe(true);

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));

    const writeRequests: Array<{ method: string; path: string }> = [];
    page.on("request", (req) => {
      const method = req.method().toUpperCase();
      if (method === "GET" || method === "HEAD" || method === "OPTIONS") return;
      const pathname = new URL(req.url()).pathname;
      if (pathname.startsWith("/api/")) {
        writeRequests.push({ method, path: pathname });
      }
    });

    await page.goto(`${server.url}/settings/connections?tab=external-bots`);
    await expect(page.getByTestId("settings-shell")).toBeVisible();
    await expect(page.getByTestId("external-bot-row-muse-e2e")).toBeVisible();

    const openOption = page.getByTestId("external-bot-room-option-room-ext-open");
    await expect(openOption).toHaveCount(1);
    await expect(openOption).toContainText("외부 봇 열린 대화");

    const sameOption1 = page.getByTestId("external-bot-room-option-room-same-1");
    const sameOption2 = page.getByTestId("external-bot-room-option-room-same-2");
    await expect(sameOption1).toContainText("디자인 회의");
    await expect(sameOption1).toContainText("room-same-1");
    await expect(sameOption1).toHaveAttribute("aria-label", /room-same-1/);
    await expect(sameOption2).toContainText("디자인 회의");
    await expect(sameOption2).toContainText("room-same-2");
    await expect(sameOption2).toHaveAttribute("aria-label", /room-same-2/);

    const renameRes = await page.request.patch(`${server.url}/api/bots/rooms/room-same-2`, {
      headers,
      data: { name: "새 이름 대화" },
    });
    expect(renameRes.ok()).toBe(true);
    await page.getByTestId("connections-refresh-btn").click();
    await expect(sameOption2).toContainText("새 이름 대화");
    await expect(sameOption1).not.toContainText("room-same-1");

    await page.getByTestId("external-bot-room-option-room-ext-missing").click();
    await page.getByTestId("external-bot-open-room-btn").click();
    await expect(page.getByTestId("external-bot-open-room-error")).toContainText("찾을 수 없어요");
    expect(new URL(page.url()).pathname).toBe("/settings/connections");

    await page.getByTestId("external-bot-room-option-room-ext-archived").click();
    await page.getByTestId("external-bot-open-room-btn").click();
    await expect(page.getByTestId("external-bot-open-room-error")).toContainText(
      "끝난 대화라 열 수 없어요",
    );
    expect(new URL(page.url()).pathname).toBe("/settings/connections");

    await openOption.click();
    await page.getByTestId("external-bot-open-room-btn").click();
    await page.waitForURL((url) => url.pathname === "/bots" && url.searchParams.get("room") === "room-ext-open");
    await expect(page.getByTestId("settings-shell")).toHaveCount(0);
    await expect(page.getByTestId("bots-content-scroll")).toContainText("외부 봇 열린 대화");

    expect(writeRequests).toEqual([]);

    await page.goBack();
    await page.waitForURL(
      (url) =>
        url.pathname === "/settings/connections" &&
        url.searchParams.get("tab") === "external-bots",
    );
    await expect(page.getByTestId("settings-shell")).toBeVisible();
  } finally {
    await server.stop();
  }
});
