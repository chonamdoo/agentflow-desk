import { expect, type Page, type Request, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

type CapabilityEntry = { capability: string; scopeJson: string };

async function openBotInspector(page: Page, serverUrl: string, launchUrl: string, botId: string) {
  await page.goto(launchUrl);
  const encodedId = encodeURIComponent(botId);
  const detailPromise = page.waitForResponse(
    (res) =>
      res.request().method() === "GET" && new URL(res.url()).pathname === `/api/bots/${encodedId}`,
  );
  await page.goto(`${serverUrl}/bots/${encodedId}`);
  const detailRes = await detailPromise;
  expect(detailRes.status()).toBe(200);
  const detail = (await detailRes.json()) as { capabilities: CapabilityEntry[] };
  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const readToggle = page.getByTestId("settings-browser-read-toggle");
  const interactToggle = page.getByTestId("settings-browser-interact-toggle");
  await expect(readToggle).toBeVisible();
  await expect(interactToggle).toBeVisible();
  return { detail, readToggle, interactToggle };
}

test("two screens changing browser capabilities detect conflicts and reload without retrying", async ({
  page,
  browser,
}) => {
  const server = await startE2eServer();
  const contextB = await browser.newContext();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setupRes = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setupRes.ok(), await setupRes.text()).toBe(true);

    const createRes = await page.request.post(`${server.url}/api/bots`, {
      headers,
      data: {
        displayName: "Concurrent Cap Bot",
        slug: "concurrent-cap-bot",
        role: "ops",
      },
    });
    expect(createRes.status()).toBe(201);
    const botId = ((await createRes.json()) as { bot: { botId: string } }).bot.botId;
    const encodedId = encodeURIComponent(botId);
    const botPath = `/api/bots/${encodedId}`;

    const projectGrantRes = await page.request.put(`${server.url}${botPath}/capabilities`, {
      headers,
      data: { capability: "project.read", scope: { projectIds: ["p1"] } },
    });
    expect(projectGrantRes.status()).toBe(200);

    const readScope = { enabled: true, allowedOrigins: ["https://example.com"] };
    const readGrantRes = await page.request.put(`${server.url}${botPath}/capabilities`, {
      headers,
      data: { capability: "browser.read", scope: readScope },
    });
    expect(readGrantRes.status()).toBe(200);

    const pageB = await contextB.newPage();
    const screenA = await openBotInspector(page, server.url, server.launchUrl, botId);
    const screenB = await openBotInspector(pageB, server.url, server.launchUrl, botId);

    const readScopeJson = screenA.detail.capabilities.find(
      (c) => c.capability === "browser.read",
    )?.scopeJson;
    expect(readScopeJson).toBeDefined();
    expect(JSON.parse(readScopeJson ?? "{}")).toEqual(readScope);
    expect(screenA.detail.capabilities).toEqual([
      { capability: "browser.read", scopeJson: readScopeJson },
      { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
    ]);
    expect(screenB.detail.capabilities).toEqual(screenA.detail.capabilities);
    await expect(screenA.readToggle).toHaveAttribute("aria-pressed", "true");
    await expect(screenB.readToggle).toHaveAttribute("aria-pressed", "true");
    await expect(screenA.interactToggle).toHaveAttribute("aria-pressed", "false");
    await expect(screenB.interactToggle).toHaveAttribute("aria-pressed", "false");

    const cdpB = await contextB.newCDPSession(pageB);
    await cdpB.send("Network.enable");
    const setLatencyB = (latency: number) =>
      cdpB.send("Network.emulateNetworkConditions", {
        offline: false,
        latency,
        downloadThroughput: -1,
        uploadThroughput: -1,
      });

    const patchesFromB: Array<Record<string, unknown>> = [];
    pageB.on("request", (req) => {
      if (req.method() === "PATCH" && new URL(req.url()).pathname === botPath) {
        patchesFromB.push((req.postDataJSON() ?? {}) as Record<string, unknown>);
      }
    });

    await setLatencyB(5_000);
    const saveAPromise = page.waitForResponse(
      (res) => res.request().method() === "PATCH" && new URL(res.url()).pathname === botPath,
    );
    await screenA.interactToggle.click();
    const saveARes = await saveAPromise;
    expect(saveARes.status()).toBe(200);
    await expect(screenA.interactToggle).toHaveAttribute("aria-pressed", "true");

    let conflictSeen = false;
    const reloadsAfterConflict: Request[] = [];
    pageB.on("response", (res) => {
      if (
        res.request().method() === "PATCH" &&
        new URL(res.url()).pathname === botPath &&
        res.status() === 409
      ) {
        conflictSeen = true;
      }
    });
    pageB.on("request", (req) => {
      if (conflictSeen && req.method() === "GET" && new URL(req.url()).pathname === botPath) {
        reloadsAfterConflict.push(req);
      }
    });
    const saveBPromise = pageB.waitForResponse(
      (res) => res.request().method() === "PATCH" && new URL(res.url()).pathname === botPath,
    );
    await screenB.interactToggle.click();
    const saveBRes = await saveBPromise;
    expect(saveBRes.status()).toBe(409);
    const saveBBody = (await saveBRes.json()) as { error?: { code?: string } };
    expect(saveBBody.error?.code).toBe("bot_capabilities_changed");

    await setLatencyB(0);
    await expect
      .poll(async () => {
        for (const req of reloadsAfterConflict) {
          const res = await req.response();
          if (res !== null) return res.status();
        }
        return null;
      })
      .toBe(200);

    await expect(pageB.getByTestId("bot-inspector").getByRole("alert")).toContainText(
      "다른 화면에서 이 봇의 권한이 바뀌어 저장하지 않았어요.",
    );
    await expect(screenB.interactToggle).toHaveAttribute("aria-pressed", "true");
    expect(patchesFromB).toHaveLength(1);
    expect(patchesFromB[0]).toEqual({
      capabilities: [
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
        { capability: "browser.read", scopeJson: '{"enabled":true}' },
        { capability: "browser.interact", scopeJson: "{}" },
      ],
      expectedCapabilities: [
        { capability: "browser.read", scopeJson: readScopeJson },
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
      ],
    });

    const savedRes = await page.request.get(`${server.url}${botPath}`, { headers });
    expect(savedRes.status()).toBe(200);
    const saved = (await savedRes.json()) as { capabilities: CapabilityEntry[] };
    expect(saved.capabilities).toEqual([
      { capability: "browser.interact", scopeJson: "{}" },
      { capability: "browser.read", scopeJson: readScopeJson },
      { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
    ]);

    const retryBPromise = pageB.waitForResponse(
      (res) => res.request().method() === "PATCH" && new URL(res.url()).pathname === botPath,
    );
    await screenB.interactToggle.click();
    const retryBRes = await retryBPromise;
    expect(retryBRes.status()).toBe(200);
    await expect(screenB.interactToggle).toHaveAttribute("aria-pressed", "false");
    expect(patchesFromB).toHaveLength(2);
    expect(patchesFromB[1]).toEqual({
      capabilities: [
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
        { capability: "browser.read", scopeJson: '{"enabled":true}' },
      ],
      expectedCapabilities: [
        { capability: "browser.interact", scopeJson: "{}" },
        { capability: "browser.read", scopeJson: readScopeJson },
        { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
      ],
    });

    const afterRetry = (await (
      await page.request.get(`${server.url}${botPath}`, { headers })
    ).json()) as { capabilities: CapabilityEntry[] };
    expect(afterRetry.capabilities).toEqual([
      { capability: "browser.read", scopeJson: readScopeJson },
      { capability: "project.read", scopeJson: '{"projectIds":["p1"]}' },
    ]);
  } finally {
    await contextB.close();
    await server.stop();
  }
});
