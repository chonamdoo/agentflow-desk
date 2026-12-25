import {
  createServer as createHttpServer,
  type IncomingMessage,
  type ServerResponse,
} from "node:http";
import { connect as netConnect, type Socket } from "node:net";
import { expect, type Page, test } from "@playwright/test";
import { enSettings } from "../src/lib/i18n/messages/en-settings";
import { koSettings } from "../src/lib/i18n/messages/ko-settings";
import { startE2eServer } from "./support/server";

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function localized(key: keyof typeof enSettings & keyof typeof koSettings): RegExp {
  return new RegExp(`^(${escapeRegExp(koSettings[key])}|${escapeRegExp(enSettings[key])})$`);
}

function encodeWsTextFrame(text: string): Buffer {
  const payload = Buffer.from(text, "utf8");
  if (payload.length < 126) {
    return Buffer.concat([Buffer.from([0x81, payload.length]), payload]);
  }
  const header = Buffer.alloc(4);
  header[0] = 0x81;
  header[1] = 126;
  header.writeUInt16BE(payload.length, 2);
  return Buffer.concat([header, payload]);
}

async function readRequestBody(req: IncomingMessage): Promise<Buffer> {
  const chunks: Buffer[] = [];
  for await (const chunk of req) {
    chunks.push(typeof chunk === "string" ? Buffer.from(chunk) : chunk);
  }
  return Buffer.concat(chunks);
}

interface RelayControl {
  snapshotMode: "available" | "hold-real" | "real" | "fail-500";
  personalMode: "open" | "real-drafts" | "real";
  heldSnapshotHits: number;
  realSnapshotHits: number;
  failedSnapshotHits: number;
  applyStarted: number;
  suggestionsEvaluated: boolean;
  contextAfterEvaluate: boolean;
  postDiscardPersonalRequests: number;
  trackingPostDiscard: boolean;
  wsUpgrades: number;
  lastDraft503Body: Record<string, unknown> | null;
  releaseSnapshot: PromiseWithResolvers<void>;
  releaseApply: PromiseWithResolvers<void>;
}

async function startRealServerRelay(upstreamUrl: string, token: string) {
  const upstream = new URL(upstreamUrl);
  const upstreamPort = Number(upstream.port);
  const owner = { accountId: "e2e-owner", deviceId: "e2e-browser" };
  const exampleText = "Thanks for checking in!";
  const draftBody = "See you Thursday at 2pm.";
  const styledBody = "Sounds good, see you Thursday at 2pm!";

  const control: RelayControl = {
    snapshotMode: "available",
    personalMode: "open",
    heldSnapshotHits: 0,
    realSnapshotHits: 0,
    failedSnapshotHits: 0,
    applyStarted: 0,
    suggestionsEvaluated: false,
    contextAfterEvaluate: false,
    postDiscardPersonalRequests: 0,
    trackingPostDiscard: false,
    wsUpgrades: 0,
    lastDraft503Body: null,
    releaseSnapshot: Promise.withResolvers<void>(),
    releaseApply: Promise.withResolvers<void>(),
  };

  let baseUrl = "";
  const openSockets = new Set<Socket>();
  let latestWsSocket: Socket | null = null;

  async function forwardToRealServer(
    req: IncomingMessage,
    res: ServerResponse,
    transformJson?: (body: Record<string, unknown>) => Record<string, unknown>,
  ) {
    const method = req.method ?? "GET";
    const body = method === "GET" || method === "HEAD" ? undefined : await readRequestBody(req);
    const headers = new Headers();
    for (const [key, value] of Object.entries(req.headers)) {
      const lower = key.toLowerCase();
      if (!value || lower === "host" || lower === "accept-encoding") {
        continue;
      }
      if (lower === "origin") {
        headers.set(key, upstream.origin);
        continue;
      }
      if (lower === "referer") {
        headers.set(key, String(value).replace(baseUrl, upstream.origin));
        continue;
      }
      if (Array.isArray(value)) {
        for (const item of value) headers.append(key, item);
      } else {
        headers.set(key, value);
      }
    }
    const target = `${upstream.origin}${req.url ?? "/"}`;
    const response = await fetch(target, {
      method,
      headers,
      body: body && body.length > 0 ? new Uint8Array(body) : undefined,
      redirect: "manual",
    });
    const outHeaders: Record<string, string | string[]> = {};
    response.headers.forEach((value, key) => {
      const lower = key.toLowerCase();
      if (
        lower === "content-length" ||
        lower === "transfer-encoding" ||
        lower === "content-encoding" ||
        lower === "set-cookie"
      ) {
        return;
      }
      outHeaders[key] = lower === "location" ? value.replace(upstream.origin, baseUrl) : value;
    });
    const setCookies = response.headers.getSetCookie?.() ?? [];
    if (setCookies.length > 0) {
      outHeaders["set-cookie"] = setCookies;
    }
    if (transformJson && response.ok) {
      const parsed = (await response.json()) as Record<string, unknown>;
      const rewritten = Buffer.from(JSON.stringify(transformJson(parsed)), "utf8");
      outHeaders["content-type"] = "application/json";
      outHeaders["content-length"] = String(rewritten.length);
      res.writeHead(response.status, outHeaders);
      res.end(rewritten);
      return;
    }
    const raw = Buffer.from(await response.arrayBuffer());
    if (
      method === "POST" &&
      (req.url ?? "").startsWith("/api/personal-assist/drafts") &&
      response.status === 503
    ) {
      control.lastDraft503Body = JSON.parse(raw.toString("utf8")) as Record<string, unknown>;
    }
    outHeaders["content-length"] = String(raw.length);
    res.writeHead(response.status, outHeaders);
    res.end(raw);
  }

  const httpServer = createHttpServer((req, res) => {
    void (async () => {
      const url = new URL(req.url ?? "/", "http://127.0.0.1");
      if (control.trackingPostDiscard && url.pathname.startsWith("/api/personal-assist/")) {
        control.postDiscardPersonalRequests += 1;
      }
      if (url.pathname === "/api/snapshot" && req.method === "GET") {
        if (control.snapshotMode === "available") {
          await forwardToRealServer(req, res, (body) => {
            const caps = (body.capabilities as {
              schema?: number;
              items?: Record<string, unknown>;
            }) ?? {
              schema: 1,
              items: {},
            };
            return {
              ...body,
              capabilities: {
                ...caps,
                items: {
                  ...(caps.items ?? {}),
                  "personal_assist.reply_style": { state: "available" },
                },
              },
            };
          });
          return;
        }
        if (control.snapshotMode === "fail-500") {
          control.failedSnapshotHits += 1;
          const payload = Buffer.from(
            JSON.stringify({ error: { code: "internal", message: "snapshot failed" } }),
            "utf8",
          );
          res.writeHead(500, {
            "content-type": "application/json",
            "content-length": String(payload.length),
          });
          res.end(payload);
          return;
        }
        if (control.snapshotMode === "hold-real") {
          control.heldSnapshotHits += 1;
          await control.releaseSnapshot.promise;
          control.snapshotMode = "real";
        }
        control.realSnapshotHits += 1;
        await forwardToRealServer(req, res);
        return;
      }

      if (url.pathname === "/api/personal-assist/drafts/e2e-draft-1/apply-style") {
        control.applyStarted += 1;
        await control.releaseApply.promise;
        if (!res.destroyed && !req.destroyed) {
          const payload = Buffer.from(
            JSON.stringify({ requestId: "e2e-draft-1", styledDraft: styledBody }),
            "utf8",
          );
          res.writeHead(200, {
            "content-type": "application/json",
            "cache-control": "no-store",
            "content-length": String(payload.length),
          });
          res.end(payload);
        }
        return;
      }

      if (control.personalMode !== "real") {
        if (url.pathname === "/api/personal-assist/context") {
          if (control.suggestionsEvaluated && req.method === "GET") {
            control.contextAfterEvaluate = true;
          }
          const payload = Buffer.from(JSON.stringify(owner), "utf8");
          res.writeHead(200, {
            "content-type": "application/json",
            "cache-control": "no-store",
            "content-length": String(payload.length),
          });
          res.end(payload);
          return;
        }
        if (url.pathname === "/api/personal-assist/preferences" && req.method === "GET") {
          const payload = Buffer.from(
            JSON.stringify({
              preferences: {
                accountId: owner.accountId,
                feature: "reply_style",
                optedOut: false,
                snoozedUntilMs: null,
                dismissedAtMs: null,
              },
            }),
            "utf8",
          );
          res.writeHead(200, {
            "content-type": "application/json",
            "cache-control": "no-store",
            "content-length": String(payload.length),
          });
          res.end(payload);
          return;
        }
        if (url.pathname === "/api/personal-assist/style") {
          const payload = Buffer.from(
            JSON.stringify({
              accountId: owner.accountId,
              styleActive: true,
              examples: [
                {
                  accountId: owner.accountId,
                  exampleId: "ex-1",
                  text: exampleText,
                  createdAtMs: 1766000000000,
                },
              ],
            }),
            "utf8",
          );
          res.writeHead(200, {
            "content-type": "application/json",
            "cache-control": "no-store",
            "content-length": String(payload.length),
          });
          res.end(payload);
          return;
        }
        if (url.pathname === "/api/personal-assist/drafts" && control.personalMode === "open") {
          const payload = Buffer.from(
            JSON.stringify({ requestId: "e2e-draft-1", draft: draftBody }),
            "utf8",
          );
          res.writeHead(200, {
            "content-type": "application/json",
            "cache-control": "no-store",
            "content-length": String(payload.length),
          });
          res.end(payload);
          return;
        }
        if (
          url.pathname === "/api/personal-assist/suggestions/evaluate" &&
          req.method === "POST"
        ) {
          control.suggestionsEvaluated = true;
          const payload = Buffer.from(
            JSON.stringify({
              decision: "none",
              reason: "style_exists",
            }),
            "utf8",
          );
          res.writeHead(200, {
            "content-type": "application/json",
            "cache-control": "no-store",
            "content-length": String(payload.length),
          });
          res.end(payload);
          return;
        }
      }

      await forwardToRealServer(req, res);
    })().catch(() => {
      if (!res.headersSent) {
        res.writeHead(502);
        res.end();
      }
    });
  });

  httpServer.on("upgrade", (req, clientSocket, head) => {
    const socket = clientSocket as Socket;
    openSockets.add(socket);
    const upstreamSocket = netConnect(upstreamPort, "127.0.0.1");
    openSockets.add(upstreamSocket);

    const headerLines = [`${req.method ?? "GET"} ${req.url ?? "/ws"} HTTP/1.1`];
    for (let i = 0; i < req.rawHeaders.length; i += 2) {
      const name = req.rawHeaders[i] ?? "";
      const val = req.rawHeaders[i + 1] ?? "";
      const lower = name.toLowerCase();
      if (lower === "host") {
        headerLines.push(`Host: ${upstream.host}`);
      } else if (lower === "origin") {
        headerLines.push(`Origin: ${upstream.origin}`);
      } else {
        headerLines.push(`${name}: ${val}`);
      }
    }
    headerLines.push("", "");

    let upgraded = false;
    let responsePrefix = Buffer.alloc(0);

    upstreamSocket.on("connect", () => {
      upstreamSocket.write(headerLines.join("\r\n"));
      if (head.length > 0) upstreamSocket.write(head);
    });
    upstreamSocket.on("data", (chunk: Buffer) => {
      if (!socket.destroyed) socket.write(chunk);
      if (!upgraded) {
        responsePrefix = Buffer.concat([responsePrefix, chunk]);
        const headEnd = responsePrefix.indexOf("\r\n\r\n");
        if (headEnd !== -1) {
          upgraded = true;
          const headText = responsePrefix.subarray(0, headEnd).toString("utf8");
          if (headText.startsWith("HTTP/1.1 101")) {
            latestWsSocket = socket;
            control.wsUpgrades += 1;
          }
        }
      }
    });
    socket.on("data", (chunk: Buffer) => {
      if (!upstreamSocket.destroyed) upstreamSocket.write(chunk);
    });
    const cleanup = () => {
      openSockets.delete(socket);
      openSockets.delete(upstreamSocket);
      if (latestWsSocket === socket) latestWsSocket = null;
      if (!socket.destroyed) socket.destroy();
      if (!upstreamSocket.destroyed) upstreamSocket.destroy();
    };
    socket.on("close", cleanup);
    socket.on("error", cleanup);
    upstreamSocket.on("close", cleanup);
    upstreamSocket.on("error", cleanup);
  });

  await new Promise<void>((resolve) => httpServer.listen(0, "127.0.0.1", resolve));
  const address = httpServer.address();
  if (!address || typeof address === "string") {
    throw new Error("Relay failed to bind ephemeral port");
  }
  baseUrl = `http://127.0.0.1:${address.port}`;

  return {
    baseUrl,
    launchUrl: `${baseUrl}/?token=${token}`,
    exampleText,
    draftBody,
    styledBody,
    control,
    sendWsEvent(payload: unknown) {
      if (!latestWsSocket || latestWsSocket.destroyed) {
        throw new Error("No active WebSocket connection");
      }
      latestWsSocket.write(encodeWsTextFrame(JSON.stringify(payload)));
    },
    async close() {
      control.releaseSnapshot.resolve();
      control.releaseApply.resolve();
      for (const socket of openSockets) {
        if (!socket.destroyed) socket.destroy();
      }
      openSockets.clear();
      httpServer.closeAllConnections();
      await new Promise<void>((resolve) => httpServer.close(() => resolve()));
    },
  };
}

async function expectNoPersonalControls(page: Page) {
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
      "settings.personalStyle.retry",
    ] as const) {
      await expect(page.getByText(copy[key], { exact: true })).toHaveCount(0);
    }
  }
}

test("discards open draft immediately on personal_assist.capability_changed, drops late response, refetches real snapshot and stays blocked", async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await startE2eServer();
  const relay = await startRealServerRelay(server.url, server.token);
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    const realSnapshot = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(realSnapshot.ok()).toBe(true);
    expect((await realSnapshot.json()).capabilities.items["personal_assist.reply_style"]).toEqual({
      state: "unavailable",
      reason: "disabled",
    });

    await page.goto(relay.launchUrl);
    await expect.poll(() => relay.control.wsUpgrades).toBeGreaterThan(0);
    const upgradesBeforeSettings = relay.control.wsUpgrades;
    await page.goto(`${relay.baseUrl}/settings/general`);
    await expect.poll(() => relay.control.wsUpgrades).toBeGreaterThan(upgradesBeforeSettings);

    const styleInput = page.getByLabel(localized("settings.personalStyle.input"));
    await expect(styleInput).toBeVisible();
    await expect(page.getByText(relay.exampleText, { exact: true })).toBeVisible();
    await styleInput.fill("Unsaved temporary reply example");

    await page.getByRole("button", { name: localized("settings.personalDraft.start") }).click();
    await page
      .getByLabel(localized("settings.personalDraft.request"))
      .fill("Confirm Thursday at 2pm");
    await page.getByRole("button", { name: localized("settings.personalDraft.create") }).click();

    const draftInput = page.getByLabel(localized("settings.personalDraft.input"));
    await expect(draftInput).toHaveValue(relay.draftBody);

    await expect.poll(() => relay.control.contextAfterEvaluate).toBe(true);

    await page.getByRole("button", { name: localized("settings.personalDraft.apply") }).click();
    await expect.poll(() => relay.control.applyStarted).toBe(1);

    relay.control.snapshotMode = "hold-real";
    relay.control.personalMode = "real";
    relay.control.trackingPostDiscard = true;

    const realSnapshotDone = page.waitForResponse(
      (res) => new URL(res.url()).pathname === "/api/snapshot" && res.ok(),
    );

    relay.sendWsEvent({
      type: "events",
      events: [
        {
          seq: 0,
          type: "personal_assist.capability_changed",
          payload: {},
          sessionId: null,
          ts: Date.now(),
        },
      ],
    });

    await expectNoPersonalControls(page);
    await expect(page.getByText(relay.exampleText, { exact: true })).toHaveCount(0);
    await expect.poll(() => relay.control.heldSnapshotHits).toBe(1);

    relay.control.releaseApply.resolve();
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    await expectNoPersonalControls(page);
    await expect(page.getByText(relay.styledBody, { exact: true })).toHaveCount(0);

    relay.control.releaseSnapshot.resolve();
    const settledSnapshot = await realSnapshotDone;
    expect(
      (await settledSnapshot.json()).capabilities.items["personal_assist.reply_style"],
    ).toEqual({
      state: "unavailable",
      reason: "disabled",
    });

    await expectNoPersonalControls(page);
    expect(relay.control.postDiscardPersonalRequests).toBe(0);
  } finally {
    await relay.close();
    await server.stop();
  }
});

test("discards on real af-desk-server HTTP 503, stays blocked on failed snapshot refetch, and requires context re-verification", async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await startE2eServer();
  const relay = await startRealServerRelay(server.url, server.token);
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    relay.control.personalMode = "real-drafts";
    await page.goto(relay.launchUrl);
    await expect.poll(() => relay.control.wsUpgrades).toBeGreaterThan(0);
    const upgradesBeforeSettings = relay.control.wsUpgrades;
    await page.goto(`${relay.baseUrl}/settings/general`);
    await expect.poll(() => relay.control.wsUpgrades).toBeGreaterThan(upgradesBeforeSettings);

    await page.getByRole("button", { name: localized("settings.personalDraft.start") }).click();
    await page
      .getByLabel(localized("settings.personalDraft.request"))
      .fill("Trigger real 503 discard");

    relay.control.snapshotMode = "real";
    const draft503 = page.waitForResponse(
      (res) =>
        new URL(res.url()).pathname === "/api/personal-assist/drafts" &&
        res.request().method() === "POST",
    );
    const refetchAfter503 = page.waitForResponse(
      (res) => new URL(res.url()).pathname === "/api/snapshot" && res.ok(),
    );

    await page.getByRole("button", { name: localized("settings.personalDraft.create") }).click();

    const real503Response = await draft503;
    expect(real503Response.status()).toBe(503);
    expect(real503Response.headers()["cache-control"]).toBe("no-store");
    expect((relay.control.lastDraft503Body as { error?: unknown } | null)?.error).toMatchObject({
      code: "capability_unavailable",
      capability: "personal_assist.reply_style",
      reason: "disabled",
    });

    await refetchAfter503;
    expect(relay.control.realSnapshotHits).toBeGreaterThanOrEqual(1);
    await expectNoPersonalControls(page);

    relay.control.snapshotMode = "available";
    relay.control.personalMode = "real-drafts";
    const upgradesBeforeReload = relay.control.wsUpgrades;
    await page.goto(`${relay.baseUrl}/settings/general`);
    await expect.poll(() => relay.control.wsUpgrades).toBeGreaterThan(upgradesBeforeReload);

    const styleInput = page.getByLabel(localized("settings.personalStyle.input"));
    await expect(styleInput).toBeVisible();
    await styleInput.fill("Temporary unsaved text before revoke");

    relay.control.snapshotMode = "fail-500";
    relay.sendWsEvent({
      type: "events",
      events: [
        {
          seq: 0,
          type: "personal_assist.access_revoked",
          payload: {},
          sessionId: null,
          ts: Date.now(),
        },
      ],
    });

    await expectNoPersonalControls(page);
    await expect.poll(() => relay.control.failedSnapshotHits).toBe(1);
    await expectNoPersonalControls(page);

    relay.control.snapshotMode = "available";
    relay.control.personalMode = "real";
    const realContext503 = page.waitForResponse(
      (res) => new URL(res.url()).pathname === "/api/personal-assist/context",
    );
    relay.sendWsEvent({
      type: "events",
      events: [
        {
          seq: 0,
          type: "personal_assist.capability_changed",
          payload: {},
          sessionId: null,
          ts: Date.now(),
        },
      ],
    });

    const contextResponse = await realContext503;
    expect(contextResponse.status()).toBe(503);
    await expectNoPersonalControls(page);
  } finally {
    await relay.close();
    await server.stop();
  }
});
