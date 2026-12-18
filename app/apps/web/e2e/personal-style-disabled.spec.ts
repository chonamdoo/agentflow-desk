import { expect, type Page, test } from "@playwright/test";
import { enSettings } from "../src/lib/i18n/messages/en-settings";
import { koSettings } from "../src/lib/i18n/messages/ko-settings";
import { type E2eServer, startE2eServer } from "./support/server";

const DRAFT_PATH = "/api/personal-assist/drafts";

async function expectReplyStyleDisabled(page: Page, server: E2eServer) {
  const headers = { authorization: `Bearer ${server.token}` };
  const snapshot = await page.request.get(`${server.url}/api/snapshot`, { headers });
  expect(snapshot.ok()).toBe(true);
  expect((await snapshot.json()).capabilities.items["personal_assist.reply_style"]).toEqual({
    state: "unavailable",
    reason: "disabled",
  });
  for (const [path, data] of [
    [
      DRAFT_PATH,
      { clientRequestId: "9af75cb2-27d8-4ad0-aa22-cc3dbc418e72", input: "synthetic reply" },
    ],
    [`${DRAFT_PATH}/synthetic-draft/apply-style`, {}],
  ] as const) {
    const refused = await page.request.post(`${server.url}${path}`, { headers, data });
    expect(refused.status(), path).toBe(503);
    expect(refused.headers()["cache-control"], path).toBe("no-store");
    expect((await refused.json()).error, path).toMatchObject({
      code: "capability_unavailable",
      capability: "personal_assist.reply_style",
      reason: "disabled",
    });
  }
}

async function expectNoDraftControls(page: Page) {
  for (const copy of [koSettings, enSettings]) {
    for (const key of [
      "start",
      "create",
      "closeRequest",
      "another",
      "apply",
      "cancel",
      "undo",
      "retryOpen",
    ] as const) {
      await expect(
        page.getByRole("button", {
          name: copy[`settings.personalDraft.${key}`],
          exact: true,
          includeHidden: true,
        }),
      ).toHaveCount(0);
    }
    for (const key of [
      "settings.personalDraft.request",
      "settings.personalDraft.input",
      "settings.personalStyle.input",
    ] as const) {
      await expect(page.getByLabel(copy[key], { exact: true })).toHaveCount(0);
    }
    for (const key of [
      "settings.personalDraft.title",
      "settings.personalDraft.help",
      "settings.personalDraft.ended",
    ] as const) {
      await expect(page.getByText(copy[key], { exact: true })).toHaveCount(0);
    }
  }
}

async function visitEverySettingsSection(page: Page) {
  const rail = page.getByTestId("settings-rail");
  await expect(rail.locator('[data-section="general"]')).toBeVisible();
  const sections = await rail
    .locator("[data-section]")
    .evaluateAll((links) => links.map((link) => link.getAttribute("data-section") ?? ""));
  expect(sections).toEqual(expect.arrayContaining(["general", "updates"]));
  for (const section of [...sections, "general"]) {
    const link = rail.locator(`[data-section="${section}"]`);
    await link.click();
    await expect(link).toHaveAttribute("aria-current", "page");
    await expect(page.getByTestId("settings-section-heading")).toBeVisible();
    if (section === "updates") await expect(page.getByTestId("network-settings")).toBeVisible();
    if (section === "general") {
      await page
        .getByTestId("response-style-preset-selector")
        .getByRole("button", { name: /^(Custom|직접 입력)$/ })
        .click();
      await expect(page.getByTestId("response-style-custom-textarea")).toBeVisible();
    }
    await expectNoDraftControls(page);
  }
}

async function visitNetworkDeepLink(page: Page, server: E2eServer) {
  await page.goto(`${server.url}/settings/network`);
  await expect(page).toHaveURL(`${server.url}/settings/network`);
  await expect(page.getByTestId("network-settings")).toBeVisible();
  await expect(
    page.getByTestId("settings-rail").locator('[data-section="updates"]'),
  ).toHaveAttribute("aria-current", "page");
  await expectNoDraftControls(page);
}

test("disabled reply style exposes no draft editor across settings, reconnect and restart", async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await startE2eServer();
  try {
    const personalRequests: string[] = [];
    page.on("request", (request) => {
      const { pathname } = new URL(request.url());
      if (pathname.startsWith("/api/personal-assist/")) {
        personalRequests.push(`${request.method()} ${pathname}`);
      }
    });
    let hellos = 0;
    let dropSocket: (() => Promise<void>) | undefined;
    await page.routeWebSocket(
      (url) => url.pathname === "/ws",
      (socket) => {
        const upstream = socket.connectToServer();
        upstream.onMessage((message) => {
          if (JSON.parse(String(message)).type === "hello") hellos += 1;
          socket.send(message);
        });
        dropSocket = async () => {
          await upstream.close();
          await socket.close();
        };
      },
    );

    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);
    await expectReplyStyleDisabled(page, server);

    await page.goto(server.launchUrl);
    await visitNetworkDeepLink(page, server);
    await expect.poll(() => hellos).toBeGreaterThan(0);
    const beforeGeneral = hellos;
    await page.goto(`${server.url}/settings/general`);
    await visitEverySettingsSection(page);
    await expect.poll(() => hellos).toBeGreaterThan(beforeGeneral);

    const beforeDrop = hellos;
    await page.context().setOffline(true);
    try {
      await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
      expect(dropSocket).toBeDefined();
      await dropSocket?.();
      await expectNoDraftControls(page);
    } finally {
      await page.context().setOffline(false);
    }
    await expect.poll(() => hellos, { timeout: 20_000 }).toBeGreaterThan(beforeDrop);
    await expect(page.getByTestId("response-style-custom-textarea")).toBeVisible();
    await visitEverySettingsSection(page);
    await visitNetworkDeepLink(page, server);

    const enable = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { personalAssist: { replyStyleEnabled: true } },
    });
    expect(enable.status()).toBe(409);
    await expectReplyStyleDisabled(page, server);

    await page.goto("about:blank");
    await server.restart();
    await expectReplyStyleDisabled(page, server);
    await page.goto(server.launchUrl);
    await visitNetworkDeepLink(page, server);
    await page.goto(`${server.url}/settings/general`);
    await visitEverySettingsSection(page);
    expect(personalRequests).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("disabled reply style keeps personal examples private on real af-desk-server", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const requests: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (url.pathname.startsWith("/api/personal-assist/")) requests.push(url.pathname);
    });
    await page.goto(server.launchUrl);
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);
    const snapshot = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapshot.ok()).toBe(true);
    expect((await snapshot.json()).capabilities.items["personal_assist.reply_style"]).toEqual({
      state: "unavailable",
      reason: "disabled",
    });
    for (const [route, anchor] of [
      ["general", "response-style-preset-selector"],
      ["network", "network-settings"],
      ["general", "response-style-preset-selector"],
    ] as const) {
      const ready = page.waitForResponse(
        (r) => new URL(r.url()).pathname === "/api/snapshot" && r.ok(),
      );
      await page.goto(`${server.url}/settings/${route}`);
      await ready;
      await expect(page.getByTestId(anchor)).toBeVisible();
      if (route === "general") {
        await page
          .getByTestId(anchor)
          .getByRole("button", { name: /^(Custom|직접 입력)$/ })
          .click();
        await expect(page.getByTestId("response-style-custom-textarea")).toBeVisible();
      }
      await expect(
        page.getByText(/개인 답장 예문|Personal reply examples|Reply example access/),
      ).toHaveCount(0);
      expect(requests).toEqual([]);
    }
  } finally {
    await server.stop();
  }
});
