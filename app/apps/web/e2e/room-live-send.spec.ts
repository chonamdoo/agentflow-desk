import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import {
  createServer,
  request as httpRequest,
  type IncomingHttpHeaders,
  type Server,
} from "node:http";
import { type AddressInfo, connect as netConnect, type Socket } from "node:net";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { expectComposerValue } from "./support/composer";
import { type ProxyHttpHook, startLoopbackProxy } from "./support/loopback-proxy";
import { startE2eServer } from "./support/server";
import { captureLayout, layoutSizes } from "./support/web-layout";

interface AckDropProxy {
  readonly url: string;
  armDropOnce(pathSuffix: string): void;
  holdUnavailable(
    message?: string,
    pathSuffix?: string,
  ): { firstPost: string | null; restore(): void };
  getDropped(): { readonly requestBody: string; readonly firstId: string | undefined };
  stop(): Promise<void>;
}

async function startAckDropProxy(targetOrigin: string): Promise<AckDropProxy> {
  const upstream = new URL(targetOrigin);
  let armedSuffix: string | null = null;
  let outage: {
    released: Promise<void>;
    restore(): void;
    firstPost: string | null;
    message: string | undefined;
    pathSuffix: string | undefined;
  } | null = null;
  let droppedRequestBody = "";
  let droppedFirstId: string | undefined;
  let proxyHost = "";
  const sockets = new Set<Socket>();

  const rewriteReqHeaders = (raw: IncomingHttpHeaders): IncomingHttpHeaders => {
    const next: IncomingHttpHeaders = { ...raw, host: upstream.host };
    if (typeof next.origin === "string" && proxyHost) {
      next.origin = next.origin.replaceAll(proxyHost, upstream.host);
    }
    if (typeof next.referer === "string" && proxyHost) {
      next.referer = next.referer.replaceAll(proxyHost, upstream.host);
    }
    return next;
  };

  const rewriteResHeaders = (raw: IncomingHttpHeaders): IncomingHttpHeaders => {
    const next: IncomingHttpHeaders = { ...raw };
    if (proxyHost) {
      for (const key of ["location", "content-security-policy"]) {
        const val = next[key];
        if (typeof val === "string") {
          next[key] = val.replaceAll(upstream.host, proxyHost);
        }
      }
    }
    return next;
  };

  const server: Server = createServer((clientReq, clientRes) => {
    const reqUrl = clientReq.url ?? "/";
    if (
      outage &&
      (!outage.pathSuffix || (clientReq.method === "POST" && reqUrl.endsWith(outage.pathSuffix)))
    ) {
      if (clientReq.method === "POST") outage.firstPost ??= reqUrl;
      const { message, released } = outage;
      void released.then(() => {
        if (clientRes.destroyed) return;
        clientRes.writeHead(503, { "Content-Type": message ? "application/json" : "text/plain" });
        clientRes.end(message ? JSON.stringify({ error: { message } }) : undefined);
      });
      return;
    }
    const shouldDrop =
      armedSuffix !== null && clientReq.method === "POST" && reqUrl.endsWith(armedSuffix);
    if (shouldDrop) {
      armedSuffix = null;
      const reqChunks: Buffer[] = [];
      clientReq.on("data", (chunk: Buffer) => reqChunks.push(chunk));
      clientReq.on("end", () => {
        const bodyBuf = Buffer.concat(reqChunks);
        droppedRequestBody = bodyBuf.toString("utf8");
        const upReq = httpRequest(
          {
            hostname: upstream.hostname,
            port: upstream.port,
            method: clientReq.method,
            path: reqUrl,
            headers: rewriteReqHeaders(clientReq.headers),
          },
          (upRes) => {
            const resChunks: Buffer[] = [];
            upRes.on("data", (chunk: Buffer) => resChunks.push(chunk));
            upRes.on("end", () => {
              if (upRes.statusCode === 200) {
                try {
                  const rawRes = Buffer.concat(resChunks);
                  const encoding = String(upRes.headers["content-encoding"] ?? "")
                    .trim()
                    .toLowerCase();
                  const decodedRes =
                    encoding === "gzip" || encoding === "x-gzip" ? gunzipSync(rawRes) : rawRes;
                  const parsed = JSON.parse(decodedRes.toString("utf8")) as {
                    queueItem?: { queueId?: string };
                    message?: { messageId?: string };
                  };
                  droppedFirstId = parsed.queueItem?.queueId ?? parsed.message?.messageId;
                } catch {
                  droppedFirstId = undefined;
                }
              }
              clientRes.writeHead(200, {
                "content-type": "application/json",
                "content-length": "256",
                connection: "close",
              });
              clientRes.write("{", () => {
                clientReq.socket.destroy();
              });
            });
          },
        );
        upReq.on("error", () => clientReq.socket.destroy());
        upReq.end(bodyBuf);
      });
      return;
    }

    const upReq = httpRequest(
      {
        hostname: upstream.hostname,
        port: upstream.port,
        method: clientReq.method,
        path: reqUrl,
        headers: rewriteReqHeaders(clientReq.headers),
      },
      (upRes) => {
        clientRes.writeHead(upRes.statusCode ?? 502, rewriteResHeaders(upRes.headers));
        upRes.pipe(clientRes);
      },
    );
    upReq.on("error", () => {
      if (!clientRes.headersSent) clientRes.writeHead(502);
      clientRes.end();
    });
    clientReq.pipe(upReq);
  });

  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
  });

  server.on("upgrade", (req, clientSocket, head) => {
    const upSocket = netConnect(Number(upstream.port), upstream.hostname, () => {
      sockets.add(upSocket);
      upSocket.on("close", () => sockets.delete(upSocket));
      const headers = rewriteReqHeaders(req.headers);
      let raw = `${req.method} ${req.url} HTTP/${req.httpVersion}\r\n`;
      for (const [k, v] of Object.entries(headers)) {
        if (v === undefined) continue;
        if (Array.isArray(v)) {
          for (const item of v) raw += `${k}: ${item}\r\n`;
        } else {
          raw += `${k}: ${v}\r\n`;
        }
      }
      raw += "\r\n";
      upSocket.write(raw);
      if (head.length > 0) upSocket.write(head);
      upSocket.pipe(clientSocket);
      clientSocket.pipe(upSocket);
    });
    upSocket.on("error", () => clientSocket.destroy());
    clientSocket.on("error", () => upSocket.destroy());
  });

  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve());
  });
  const addr = server.address() as AddressInfo;
  proxyHost = `127.0.0.1:${addr.port}`;
  return {
    url: `http://${proxyHost}`,
    holdUnavailable(message, pathSuffix) {
      const release = Promise.withResolvers<void>();
      outage = {
        released: release.promise,
        firstPost: null,
        message,
        pathSuffix,
        restore() {
          outage = null;
          release.resolve();
        },
      };
      return outage;
    },
    armDropOnce(pathSuffix: string) {
      droppedRequestBody = "";
      droppedFirstId = undefined;
      armedSuffix = pathSuffix;
    },
    getDropped() {
      return { requestBody: droppedRequestBody, firstId: droppedFirstId };
    },
    stop() {
      outage?.restore();
      return new Promise<void>((resolve) => {
        for (const sock of sockets) sock.destroy();
        sockets.clear();
        server.closeAllConnections();
        server.close(() => resolve());
      });
    },
  };
}

async function countOutboxEntries(page: Page): Promise<number> {
  return page.evaluate(
    () =>
      new Promise<number>((resolve, reject) => {
        const req = indexedDB.open("room-outbox", 2);
        req.onupgradeneeded = () => {
          const db = req.result;
          if (!db.objectStoreNames.contains("entries")) {
            db.createObjectStore("entries").createIndex("savedAt", "savedAt");
          }
        };
        req.onerror = () => reject(req.error);
        req.onsuccess = () => {
          const db = req.result;
          const tx = db.transaction("entries", "readonly");
          const countReq = tx.objectStore("entries").count();
          tx.oncomplete = () => {
            db.close();
            resolve(countReq.result);
          };
          tx.onerror = () => {
            db.close();
            reject(tx.error);
          };
        };
      }),
  );
}

async function disconnectDuringOutboxSave(page: Page) {
  const release = await page.evaluateHandle(async () => {
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open("room-outbox", 2);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const transaction = db.transaction("entries", "readonly");
    const store = transaction.objectStore("entries");
    let holding = true;
    const keepOpen = () => {
      if (holding) store.count().onsuccess = keepOpen;
    };
    transaction.oncomplete = () => db.close();
    keepOpen();
    return () => {
      holding = false;
    };
  });
  try {
    const input = page.getByTestId("room-composer-input");
    await input.press("Enter");
    await expect(input).toBeDisabled();
    await page.context().setOffline(true);
  } finally {
    await release.evaluate((unlock) => unlock());
    await release.dispose();
  }
}

for (const [width, height] of [
  [568, 320],
  [390, 844],
  [1440, 900],
] as const) {
  test(`bot answer stop retries in place after gateway 503 at ${width}x${height}`, async ({
    page,
    browserName,
  }) => {
    test.setTimeout(90_000);
    const server = await startE2eServer({
      env: (base, env) => {
        const script = join(base, "held-answer.mjs");
        writeFileSync(
          script,
          `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/ASK-(STOP)/g)].at(-1)?.[1];
const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (ask === "STOP") await new Promise((resolve) => setTimeout(resolve, 60000));
send({ type: "result", subtype: "success", session_id: "s", result: "ANSWER-STOP", usage: { input_tokens: 120, output_tokens: 24 } });
`,
        );
        const bin = join(base, "af-bin", "held-stop-provider");
        writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
          mode: 0o755,
        });
        return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
      },
    });
    try {
      const headers = { authorization: `Bearer ${server.token}` };
      const call = async (method: string, path: string, data?: object) => {
        const res = await page.request.fetch(`${server.url}/api/${path}`, {
          method,
          headers,
          data,
        });
        expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
        return res.json();
      };
      await call("POST", "setup/complete", {});
      await call("PATCH", "settings", {
        providers: {
          allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
        },
      });
      await call("POST", "bots", {
        botId: "retry-focus",
        slug: "retry-focus",
        displayName: "Retry focus",
        role: "writer",
        instructionsMd: "Answer briefly.",
        agentHarness: "claude",
        model: discoveredModel,
      });
      const proxy = await startAckDropProxy(server.url);
      try {
        await page.setViewportSize({ width, height });
        const token = new URL(server.launchUrl).searchParams.get("token") ?? "";
        const hostStatusReady = page.waitForResponse((res) =>
          res.url().endsWith("/api/host/status"),
        );
        const landing = await page.goto(
          `${proxy.url}/bots/retry-focus?token=${encodeURIComponent(token)}`,
        );
        expect(landing?.status()).toBe(200);
        expect(landing?.request().redirectedFrom()?.url()).toBe(
          `${proxy.url}/bots/retry-focus?token=${encodeURIComponent(token)}`,
        );
        expect(landing?.request().redirectedFrom()?.redirectedFrom()).toBeNull();
        await expect(page).toHaveURL(`${proxy.url}/bots/retry-focus`);
        await (await hostStatusReady).finished();

        const actionsTrigger = page.getByTestId("ambient-actions");
        const botSettingsItem = page.getByRole("menuitem", { name: "봇 설정" });
        await expect(actionsTrigger).toBeVisible();
        await actionsTrigger.click();
        await expect(actionsTrigger).toHaveAttribute("aria-expanded", "true");
        await expect(botSettingsItem).toBeVisible();
        await page.keyboard.press("Escape");
        await expect(botSettingsItem).toHaveCount(0);
        await expect(actionsTrigger).toHaveAttribute("aria-expanded", "false");
        await expect(actionsTrigger).toBeFocused();

        const estopPosts: string[] = [];
        const stopPosts: string[] = [];
        page.on("request", (req) => {
          if (req.method() !== "POST") return;
          const pathname = new URL(req.url()).pathname;
          if (pathname.endsWith("/api/bots/estop")) estopPosts.push(pathname);
          if (/^\/api\/bots\/retry-focus\/conversations\/[^/]+\/stop$/.test(pathname)) {
            stopPosts.push(pathname);
          }
        });

        const input = page.getByTestId("bot-run-prompt-input");
        const submit = page.getByTestId("bot-run-submit-btn");
        const stop = page.getByTestId("bot-run-stop-btn");
        const progressCard = page.getByTestId("bot-chat-progress");
        await expect(input).toBeEnabled();
        await input.fill("ASK-STOP");
        await submit.click();
        await expect
          .poll(
            async () => {
              const data = (await call("GET", "bots/retry-focus/messages")) as {
                messages: Array<{ role?: string; phase?: string; conversationId?: string }>;
              };
              const last = data.messages.at(-1);
              return last?.role === "assistant" ? last.phase : null;
            },
            { timeout: 15_000 },
          )
          .toBe("pending");
        const messagesAfterSend = (await call("GET", "bots/retry-focus/messages")) as {
          messages: Array<{ conversationId?: string }>;
        };
        const conversationId = messagesAfterSend.messages.at(-1)?.conversationId ?? "";
        expect(conversationId).not.toBe("");
        const stopPath = `/api/bots/retry-focus/conversations/${encodeURIComponent(conversationId)}/stop`;

        await expect(progressCard).toBeVisible({ timeout: 10_000 });
        await expect(stop).toHaveAccessibleName("답변 멈추기");
        await expect(stop).toBeEnabled();
        if (height === 320) await stop.scrollIntoViewIfNeeded();
        else await expect(stop).toBeInViewport({ ratio: 1 });
        await stop.focus();
        await expect(stop).toBeFocused();

        const longError =
          browserName === "webkit" || height === 320
            ? "게이트웨이에서 응답을 받을 수 없습니다. ".repeat(height === 320 ? 40 : 120)
            : undefined;
        const outage = proxy.holdUnavailable(longError, stopPath);
        await page.keyboard.press("Enter");
        await expect.poll(() => outage.firstPost, { timeout: 3_000 }).toBe(stopPath);
        await expect(stop).toBeDisabled();
        await expect(input).toBeEnabled();
        await expect(page.getByTestId("bots-status-bar")).toHaveCount(0);
        await expect(page.locator("[data-opens-stop-all]")).toHaveCount(0);
        expect(await call("GET", "bots/status")).toMatchObject({ estop: false });
        const failure = page.waitForResponse(
          (res) => new URL(res.url()).pathname === stopPath && res.request().method() === "POST",
          { timeout: 5_000 },
        );
        outage.restore();
        expect((await failure).status()).toBe(503);

        const alert = page.getByTestId("bots-dispatch-error");
        await expect(alert).toBeInViewport({ ratio: 1 });
        await expect(stop).toBeEnabled();
        await expect(stop).toBeFocused();
        await expect(stop).toBeInViewport({ ratio: 1 });
        const showAll = page.getByTestId("bots-dispatch-error-more");
        if (longError) {
          await expect(alert).toContainText(longError.trim());
          const preview = await alert.evaluate((el) => ({
            height: el.getBoundingClientRect().height,
            twoLines: Number.parseFloat(getComputedStyle(el).lineHeight) * 2,
          }));
          expect(Math.abs(preview.height - preview.twoLines)).toBeLessThanOrEqual(1);
          if (height === 320) {
            const content = page.getByTestId("bots-content-scroll");
            const contentBox = await content.boundingBox();
            if (!contentBox) throw new Error("Missing content scroll");
            const visibleContent =
              Math.min(height, contentBox.y + contentBox.height) - Math.max(0, contentBox.y);
            expect(visibleContent).toBeGreaterThanOrEqual(64);
          }
          await showAll.focus();
          await expect(showAll).toBeFocused();
          await page.keyboard.press("Enter");
          const alertText = page.getByTestId("bots-dispatch-error-text");
          await expect(alertText).toHaveValue(longError.trim());
          await expect(page.getByTestId("action-sheet-close-btn")).toBeFocused();
          await page.keyboard.press("Tab");
          await expect(alertText).toBeFocused();
          expect(
            await alertText.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop),
          ).toBeGreaterThan(0);
          await expect
            .poll(async () => {
              await page.keyboard.press("PageDown");
              return alertText.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop);
            })
            .toBeLessThanOrEqual(1);
          await page.keyboard.press("Escape");
          await expect(showAll).toBeFocused();
        } else {
          await expect(alert).toBeVisible();
          await expect(showAll).toHaveCount(0);
        }

        await expect(stop).toBeEnabled();
        await expect(input).toBeEnabled();
        expect(stopPosts).toEqual([stopPath]);
        expect(estopPosts).toEqual([]);

        const retryResponsePromise = page.waitForResponse(
          (res) => new URL(res.url()).pathname === stopPath && res.request().method() === "POST",
          { timeout: 10_000 },
        );
        if (longError) {
          await stop.focus();
        }
        await expect(stop).toBeFocused();
        await page.keyboard.press("Enter");
        const retryResponse = await retryResponsePromise;
        expect(retryResponse.status()).toBe(200);
        expect(stopPosts).toEqual([stopPath, stopPath]);
        await expect
          .poll(
            async () => {
              const data = (await call("GET", "bots/retry-focus/messages")) as {
                messages: Array<{ phase?: string }>;
              };
              return data.messages.at(-1)?.phase ?? null;
            },
            { timeout: 15_000 },
          )
          .toBe("failed");
        await expect(progressCard).toHaveCount(0, { timeout: 10_000 });
        await expect(submit).toBeVisible({ timeout: 10_000 });
        const botStatus = (await call("GET", "bots/status")) as { estop?: boolean };
        expect(botStatus.estop).toBe(false);
        expect(estopPosts).toEqual([]);
      } finally {
        await proxy.stop();
      }
    } finally {
      await server.stop();
    }
  });
}

for (const width of [390, 1440]) {
  for (const mode of [
    "steer",
    "queue",
    "stop_and_send",
    "stop",
    "resume-budget",
    "resume-loop",
    "resume-race",
    "resume-archive",
    "estopped",
    "signed-out",
    "offline",
    "reconnect-draft",
    "cloned-tab",
    "cancel-no-resurrect",
    "delivery-status",
  ]) {
    test(`room ${mode} at ${width}px delivers each owner request once`, async ({ page }, info) => {
      let marker = "";
      const server = await startE2eServer({
        pinPath: true,
        env: (base, env) => {
          marker = join(base, "calls");
          const bin = join(base, "provider.mjs");
          writeFileSync(
            bin,
            `#!${process.execPath}
import {appendFileSync, existsSync} from 'node:fs';
import {setTimeout} from 'node:timers/promises';
const marker = ${JSON.stringify(marker)};
const first = !existsSync(marker);
if (first) appendFileSync(marker + '.pid', String(process.pid));
else if (!existsSync(marker + '.finished')) appendFileSync(marker + '.early', 'B');
appendFileSync(marker, first ? 'A' : 'B');
if (first) {
  const deadline = Date.now() + 30000;
  while (!existsSync(marker + '.release') && Date.now() < deadline) await setTimeout(25);
  appendFileSync(marker + '.finished', 'A');
}
console.log(JSON.stringify({type:'result',subtype:'success',session_id:first?'first':'second',result:first?'ALPHA_DONE':'BETA_DONE'}));
`,
            { mode: 0o755 },
          );
          return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
        },
      });
      try {
        const api = async (path: string, data?: object, method = data ? "POST" : "GET") => {
          const response = await page.request.fetch(`${server.url}/api/${path}`, {
            method,
            data,
            headers: { authorization: `Bearer ${server.token}` },
          });
          expect(response.ok(), `${path}: ${response.status()} ${await response.text()}`).toBe(
            true,
          );
          return response.json();
        };
        await api("setup/complete", {});
        await api(
          "settings",
          {
            providers: {
              allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
            },
          },
          "PATCH",
        );
        const members = ["alpha-bot", "beta-bot"];
        const longName = "공동작업프로젝트출시검증담당품질관리아키텍처책임자";
        for (const id of members) {
          await api("bots", {
            botId: id,
            slug: id,
            displayName: mode === "steer" && id === "beta-bot" ? longName : id,
            role: "writer",
            agentHarness: "claude",
            model: discoveredModel,
            instructionsMd: "Answer briefly.",
          });
        }
        const room = "bots/rooms/check-send";
        await api("bots/rooms", {
          roomId: "check-send",
          name: "전송 검증",
          mode: "coordinator",
          coordinatorBotId: members[0],
          members,
        });
        await page.setViewportSize({ width, height: 900 });
        if (mode === "reconnect-draft") {
          await api("settings", { appearance: { theme: "system" } }, "PATCH");
          await page.goto(server.launchUrl);
          await page.goto(`${server.url}/bots?room=check-send`);
          const input = page.getByTestId("room-composer-input");
          await input.fill("재연결 테스트 결과를 정리해 줘.");
          await page.getByTestId("room-reply-target-pill").click();
          await page.getByTestId("room-reply-option-bot-beta-bot").click();
          await page.getByTestId("room-file-input").setInputFiles({
            name: "재연결.txt",
            mimeType: "text/plain",
            buffer: Buffer.from("draft"),
          });
          const file = page.getByText("재연결.txt", { exact: true });
          await expect(file).toBeVisible();
          const posts: unknown[] = [];
          page.on("request", (req) => {
            if (req.method() === "POST" && req.url().endsWith(`/${room}/messages`)) {
              posts.push(req.postDataJSON());
            }
          });
          await page.context().setOffline(true);
          const banner = page.getByTestId("host-disconnect-banner");
          await expect(banner).toHaveCount(1);
          await expect(banner).toBeVisible();
          const reconnect = banner.getByTestId("host-disconnect-retry");
          await expect(reconnect).toBeVisible();
          if (width === 1440) {
            await expect(page.getByTestId("ambient-connection-menu")).toContainText("오프라인");
          }
          await expect(page.getByTestId("room-composer-submit-btn")).toBeDisabled();
          await input.press("Enter");
          expect(posts).toEqual([]);
          expect(await countOutboxEntries(page)).toBe(0);
          await expect(input).toBeEditable();
          await reconnect.click();
          await expect(reconnect).toBeEnabled();
          await expectComposerValue(input, "재연결 테스트 결과를 정리해 줘.");
          await expect(file).toBeVisible();
          const box = await banner.boundingBox();
          const action = await reconnect.boundingBox();
          if (!box || !action) throw new Error("Missing reconnect or banner");
          expect(action.x + action.width).toBeLessThanOrEqual(box.x + box.width + 1);
          if (width < 768) {
            await expect
              .poll(() => reconnect.boundingBox().then((rect) => rect?.height ?? 0))
              .toBeGreaterThanOrEqual(44);
          }
          for (const [screenWidth, height] of [
            ...(width === 390 ? layoutSizes(320) : []),
            ...layoutSizes(width),
          ]) {
            await page.setViewportSize({ width: screenWidth, height });
            for (const theme of ["light", "dark"] as const) {
              await page.emulateMedia({ colorScheme: theme });
              await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
              await expect(reconnect).toBeInViewport({ ratio: 1 });
              await expect(file).toBeInViewport({ ratio: 1 });
              await expect(page.getByTestId("room-composer-submit-btn")).toBeInViewport({
                ratio: 1,
              });
              const form = await page.getByTestId("room-composer-form").boundingBox();
              if (!form) throw new Error("Missing room composer");
              expect(form.width).toBeCloseTo(Math.min(680, screenWidth - 28), 0);
              expect(height - form.y - form.height).toBeLessThanOrEqual(72);
              await captureLayout(
                page.getByTestId("room-thread-view"),
                info,
                `offline-draft-${screenWidth}-${theme}`,
              );
            }
          }
          const status = page.getByText("상태 안내", { exact: true });
          const limits = page.getByTestId("room-anti-loop-banner");
          await expect(limits).toBeHidden();
          await status.press("Enter");
          await expect(limits).toBeVisible();
          await status.press("Enter");
          await expect(limits).toBeHidden();
          await page.context().setOffline(false);
          await expect(reconnect).toHaveCount(0);
          await expect(file).toBeVisible();
          expect(posts).toEqual([]);
          await page.getByTestId("room-composer-submit-btn").click();
          await expect.poll(() => existsSync(marker)).toBe(true);
          writeFileSync(`${marker}.release`, "ok");
          await expectComposerValue(input, "");
          await expect(file).toHaveCount(0);
          expect(posts).toMatchObject([
            {
              content: "재연결 테스트 결과를 정리해 줘.",
              replyTarget: { mode: "bot", botId: members[1] },
              attachments: [{ name: "재연결.txt" }],
            },
          ]);
          return;
        }
        if (mode === "cancel-no-resurrect") {
          await page.goto(server.launchUrl);
          await page.goto(`${server.url}/bots?room=check-send`);
          const input = page.getByTestId("room-composer-input");
          await expect(input).toBeEnabled();
          await input.fill("취소할 요청");
          await disconnectDuringOutboxSave(page);
          const retry = page.getByRole("button", { name: "같은 요청 다시 보내기" });
          await expect(retry).toBeDisabled();
          await expect.poll(() => countOutboxEntries(page)).toBe(1);
          await page.context().setOffline(false);
          await page.getByRole("button", { name: "새 요청으로 편집" }).click();
          await expect(input).toBeEnabled();
          await expect(retry).toHaveCount(0);
          await expect.poll(() => countOutboxEntries(page)).toBe(0);
          await page.reload();
          await expect(input).toBeEnabled();
          await expectComposerValue(input, "");
          await expect(retry).toHaveCount(0);
          await expect.poll(() => countOutboxEntries(page)).toBe(0);
          return;
        }
        if (mode === "cloned-tab") {
          const proxy = await startAckDropProxy(server.url);
          try {
            await page.goto(server.launchUrl.replace(server.url, proxy.url));
            await page.goto(`${proxy.url}/bots?room=check-send`);
            const input = page.getByTestId("room-composer-input");
            await expect(input).toBeEnabled();
            await input.fill("첫 번째 탭");
            proxy.armDropOnce(`/${room}/messages`);
            await input.press("Enter");
            const retry = page.getByRole("button", { name: "같은 요청 다시 보내기" });
            await expect(retry).toBeEnabled();
            const dropped = proxy.getDropped();
            expect(dropped.requestBody).not.toBe("");
            expect(dropped.firstId).toBeTruthy();
            await expect.poll(() => existsSync(marker)).toBe(true);
            writeFileSync(`${marker}.release`, "ok");
            await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
            const popup = page.waitForEvent("popup");
            await page.evaluate(() => {
              window.open(location.href, "_blank");
            });
            const other = await popup;
            const otherInput = other.getByTestId("room-composer-input");
            await expect(otherInput).toBeEnabled();
            await expectComposerValue(otherInput, "");
            await expect(other.getByRole("button", { name: "같은 요청 다시 보내기" })).toHaveCount(
              0,
            );
            const heldTabLocks = await page.evaluate(async () => {
              const snapshot = await navigator.locks.query();
              return (snapshot.held ?? [])
                .map((lock) => lock.name ?? "")
                .filter((name) => name.startsWith("af-room-outbox-tab:"));
            });
            expect(new Set(heldTabLocks).size).toBe(2);
            await otherInput.fill("두 번째 탭");
            await otherInput.press("Enter");
            await expect.poll(() => readFileSync(marker, "utf8")).toBe("AB");
            await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
            await expectComposerValue(otherInput, "");
            await other.close();
            await page.reload();
            await expectComposerValue(input, "첫 번째 탭");
            await expect(retry).toBeEnabled();
            const retried = page.waitForResponse(
              (res) => res.request().method() === "POST" && res.url().endsWith(`/${room}/messages`),
            );
            await retry.click();
            const retryRes = await retried;
            expect(retryRes.request().postData()).toBe(dropped.requestBody);
            expect(retryRes.status()).toBe(200);
            const retryAck = await retryRes.json();
            expect(retryAck.duplicate).toBe(true);
            expect(retryAck.queueItem?.queueId ?? retryAck.message?.messageId).toBe(
              dropped.firstId,
            );
            expect(readFileSync(marker, "utf8")).toBe("AB");
            await expect.poll(() => countOutboxEntries(page)).toBe(0);
            return;
          } finally {
            await proxy.stop();
          }
        }
        const useAckProxy = mode === "steer" || mode === "queue" || mode === "stop_and_send";
        const ackProxy = useAckProxy ? await startAckDropProxy(server.url) : null;
        const useHookProxy =
          mode === "resume-race" || mode === "resume-archive" || mode === "delivery-status";
        let hook: ProxyHttpHook | undefined;
        const hookProxy = useHookProxy
          ? await startLoopbackProxy({
              target: server.url,
              onRequest: (ctx) => hook?.(ctx),
            })
          : null;
        const appOrigin = ackProxy?.url ?? hookProxy?.url ?? server.url;
        try {
          await page.goto(server.launchUrl.replace(server.url, appOrigin));
          if (mode === "signed-out" || mode === "offline") {
            await page.goto(`${appOrigin}/bots?room=check-send`);
            const input = page.getByTestId("room-composer-input");
            await expect(input).toBeEnabled();
            await input.fill("별도 전송");
            const matches = (url: string) => url.endsWith(`/${room}/messages`);
            if (mode === "signed-out") {
              await page.context().clearCookies();
              const denied = page.waitForResponse(
                (r) => matches(r.url()) && r.request().method() === "POST",
              );
              await input.press("Enter");
              expect([401, 403]).toContain((await denied).status());
              expect((await api(room)).messages).toEqual([]);
              expect(existsSync(marker)).toBe(false);
              await expect.poll(() => countOutboxEntries(page)).toBe(0);
              return;
            }
            const requests: string[] = [];
            page.on("request", (req) => {
              if (matches(req.url()) && req.method() === "POST")
                requests.push(req.postData() ?? "");
            });
            await disconnectDuringOutboxSave(page);
            const retry = page.getByRole("button", { name: "같은 요청 다시 보내기" });
            await expect(retry).toBeDisabled();
            expect(requests).toEqual([]);
            expect(existsSync(marker)).toBe(false);
            await page.context().setOffline(false);
            await page.reload();
            await expect(retry).toBeEnabled();
            await retry.click();
            await expect.poll(() => existsSync(marker)).toBe(true);
            expect(requests).toHaveLength(1);
            expect(JSON.parse(requests[0] ?? "").content).toBe("별도 전송");
            writeFileSync(`${marker}.release`, "ok");
            await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
            await expectComposerValue(input, "");
            await expect.poll(() => countOutboxEntries(page)).toBe(0);
            await input.fill("별도 전송");
            await input.press("Enter");
            await expect.poll(() => readFileSync(marker, "utf8")).toBe("AB");
            expect(JSON.parse(requests[1] ?? "").clientMessageId).not.toEqual(
              JSON.parse(requests[0] ?? "").clientMessageId,
            );
            expect(
              (await api(room)).messages.filter(
                (m: { senderRole: string }) => m.senderRole === "user",
              ),
            ).toHaveLength(2);
            await expect.poll(() => countOutboxEntries(page)).toBe(0);
            return;
          }
          if (mode.startsWith("resume") || mode === "estopped") {
            const state =
              mode === "estopped"
                ? "ESTOPPED"
                : mode === "resume-budget"
                  ? "HALTED_BUDGET"
                  : "HALTED_LOOP";
            const halted = await api(`${room}/halt`, { state });
            expect(halted.state).toBe(state);
            await page.goto(`${appOrigin}/bots?room=check-send`);
            const input = page.getByTestId("room-composer-input");
            const resume = page.getByRole("button", { name: "재개하고 보내기" });
            const path = `/${room}/messages`;
            const posts: unknown[] = [];
            page.on("request", (req) => {
              if (req.method() === "POST" && req.url().endsWith(path))
                posts.push(req.postDataJSON());
            });
            await input.fill("보존할 초안");
            await input.press("Enter");
            await expectComposerValue(input, "보존할 초안");
            expect((await api(room)).messages).toEqual([]);
            expect(existsSync(marker)).toBe(false);
            expect(posts).toEqual([]);
            if (mode === "estopped") {
              await expect(resume).toHaveCount(0);
              await expect(page.getByTestId("room-composer-submit-btn")).toBeDisabled();
              return;
            }
            await page.getByTestId("room-reply-target-pill").click();
            await page.getByTestId("room-reply-option-bot-beta-bot").click();
            await page.getByTestId("room-file-input").setInputFiles({
              name: "resume.txt",
              mimeType: "text/plain",
              buffer: Buffer.from("resume bytes"),
            });
            await expect(page.getByText("resume.txt", { exact: true })).toBeVisible();
            const race = mode === "resume-race";
            const archive = mode === "resume-archive";
            if (race || archive) {
              hook = async (ctx) => {
                if (ctx.method !== "POST" || ctx.pathname !== `/api${path}`) return undefined;
                if (archive) {
                  await api(`${room}/archive`, { turnSeq: halted.turnSeq });
                } else {
                  await api(`${room}/messages`, {
                    content: "다른 기기",
                    resume: true,
                    turnSeq: halted.turnSeq,
                    replyTarget: { mode: "bot", botId: members[0] },
                  });
                  await expect.poll(() => existsSync(marker)).toBe(true);
                }
                return undefined;
              };
            }
            await resume.scrollIntoViewIfNeeded();
            const bounds = await resume.boundingBox();
            expect(bounds?.x).toBeGreaterThanOrEqual(0);
            expect((bounds?.x ?? 0) + (bounds?.width ?? 0)).toBeLessThanOrEqual(width);
            await page.screenshot({ path: info.outputPath("resume.png") });
            const pending = page.waitForResponse(
              (r) => r.request().method() === "POST" && r.url().endsWith(path),
            );
            await resume.click();
            const response = await pending;
            expect(response.status()).toBe(race || archive ? 409 : 200);
            expect(posts).toMatchObject([
              {
                content: "보존할 초안",
                resume: true,
                turnSeq: halted.turnSeq,
                replyTarget: { mode: "bot", botId: members[1] },
                attachments: [{ name: "resume.txt" }],
              },
            ]);
            if (archive) {
              await expect(resume).toHaveCount(0);
              const saved = await api(room);
              expect([saved.state, saved.messages, existsSync(marker)]).toEqual([
                "ARCHIVED",
                [],
                false,
              ]);
              await expect.poll(() => countOutboxEntries(page)).toBe(0);
              await page.reload();
              await expect(page).toHaveURL(`${appOrigin}/bots`);
              if (width === 390) {
                const list = page.getByTestId("mobile-bots-list");
                await expect(list).toBeVisible();
                await expect(list.getByTestId("mobile-bot-row-beta-bot")).toBeVisible();
                await expect(list.getByTestId("mobile-room-row-check-send")).toHaveCount(0);
              } else {
                const list = page.getByTestId("bots-roster-section");
                await expect(list).toBeVisible();
                await expect(list.getByTestId("bot-list-row-beta-bot")).toBeVisible();
                await expect(list.getByTestId("bot-room-row-check-send")).toHaveCount(0);
              }
              await expect(page.getByTestId("room-composer-input")).toHaveCount(0);
              expect(await countOutboxEntries(page)).toBe(0);
              await expect(resume).toHaveCount(0);
              expect(posts).toHaveLength(1);
              return;
            }
            if (race) {
              expect((await response.json()).error.code).toBe("turn_seq_conflict");
              await expect(page.getByText("resume.txt", { exact: true })).toBeVisible();
              await expect.poll(() => countOutboxEntries(page)).toBe(0);
            }
            writeFileSync(`${marker}.release`, "ok");
            await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
            await expect(page.getByTestId("room-thread-view")).toContainText("ALPHA_DONE");
            await expectComposerValue(input, race ? "보존할 초안" : "");
            expect((await api(room)).messages).toMatchObject([
              { content: race ? "다른 기기" : "보존할 초안\n\n[첨부: resume.txt]" },
              { senderBotId: race ? members[0] : members[1] },
            ]);
            expect(posts).toHaveLength(1);
            expect(readFileSync(marker, "utf8")).toBe("A");
            return;
          }
          await api(`${room}/messages`, {
            content: "첫 번째 요청",
            replyTarget: { mode: "bot", botId: members[0] },
          });
          await expect.poll(() => existsSync(marker)).toBe(true);
          await page.goto(`${appOrigin}/bots?room=check-send`);
          const initial = await api(room);
          const firstPid = readFileSync(`${marker}.pid`, "utf8");
          expect(spawnSync("ps", ["-p", firstPid, "-o", "pid="]).status).toBe(0);
          const assertCancelled = async () => {
            await expect.poll(() => spawnSync("ps", ["-p", firstPid, "-o", "pid="]).status).toBe(1);
            expect(existsSync(`${marker}.finished`)).toBe(false);
          };
          if (mode === "stop") {
            const stopping = page.waitForResponse(
              (r) => r.request().method() === "POST" && r.url().endsWith(`/${room}/stop`),
            );
            await page.getByTestId("room-composer-stop-btn").click();
            const stopped = await stopping;
            expect(stopped.status()).toBe(200);
            expect(stopped.request().postDataJSON().turnSeq).toBe(initial.turnSeq);
            await assertCancelled();
            const current = await api(room);
            expect([
              current.state,
              current.haltReason,
              current.messages,
              readFileSync(marker, "utf8"),
            ]).toEqual(["HALTED_LOOP", "manual_halt", initial.messages, "A"]);
            await expect(
              page.getByTestId("room-fsm-states").locator('[data-active="true"]'),
            ).toHaveText("직접 멈춤");
            await expect(page.getByTestId("room-composer-stop-btn")).toHaveCount(0);
            await expect(page.getByTestId("room-thread-view")).not.toContainText("ALPHA_DONE");
            const cards = page.getByTestId("room-owner-cards");
            await expect(cards).toContainText("직접 멈춤");
            await expect(cards).not.toContainText(/반복 중단|manual_halt/);
            await cards.scrollIntoViewIfNeeded();
            await page.screenshot({ path: info.outputPath("stopped.png") });
            return;
          }
          const input = page.getByTestId("room-composer-input");
          const narrow = mode === "steer" && width === 390;
          if (narrow) await page.setViewportSize({ width: 360, height: 740 });
          await page.getByTestId("room-reply-target-pill").click();
          const member = page.getByTestId("room-reply-option-bot-beta-bot");
          await expect(page.getByTestId("room-reply-target-menu")).toBeInViewport({ ratio: 1 });
          await expect(member).toBeInViewport({ ratio: 1 });
          if (mode === "steer") {
            await expect(member).toHaveAccessibleName(longName);
            expect(
              await member.locator("span").evaluate((el) => el.scrollWidth - el.clientWidth),
            ).toBe(0);
            await page.screenshot({ path: info.outputPath("long-reply-menu.png") });
          }
          await member.click();
          if (mode === "steer") {
            const selected = page.getByTestId("room-reply-target-pill");
            await expect(selected).toHaveText(`답장: ${longName}`);
            const audience = page.getByTestId("room-audience");
            await expect(audience).toContainText(longName);
            for (const label of [audience, selected.locator("span")]) {
              expect(
                await label.evaluate((el) => ({
                  horizontal: el.scrollWidth - el.clientWidth,
                  vertical: el.scrollHeight - el.clientHeight,
                })),
              ).toEqual({ horizontal: 0, vertical: 0 });
            }
            await expect(page.getByTestId("room-composer-stop-btn")).toBeInViewport({ ratio: 1 });
            await page.screenshot({ path: info.outputPath("long-reply-selected.png") });
          }
          if (narrow) await page.setViewportSize({ width, height: 900 });
          await input.fill("두 번째 요청");
          await page.getByTestId("room-file-input").setInputFiles({
            name: "second.txt",
            mimeType: "text/plain",
            buffer: Buffer.from("second bytes"),
          });
          await expect(page.getByText("second.txt", { exact: true })).toBeVisible();
          const replace = page.getByRole("button", { name: "답변 중단 후 보내기" });
          await expect(replace).toBeEnabled();
          if (mode === "queue" || mode === "stop_and_send") {
            const queue = page.getByRole("button", { name: "대기열에 추가" });
            await expect(queue).toBeEnabled();
            const writes: string[] = [];
            page.on("request", (request) => {
              if (request.method() === "POST" && request.url().includes(`/${room}/`))
                writes.push(request.url());
            });
            await page.context().setOffline(true);
            await expect(page.getByTestId("host-disconnect-banner")).toHaveCount(1);
            await expect(page.getByTestId("host-disconnect-banner")).toBeVisible();
            await replace.scrollIntoViewIfNeeded();
            await page.screenshot({
              path: info.outputPath(`offline-actions-${width}.png`),
              animations: "disabled",
            });
            await expect(queue).toBeDisabled();
            await expect(replace).toBeDisabled();
            await input.press("Enter");
            await expectComposerValue(input, "두 번째 요청");
            await expect(page.getByText("second.txt", { exact: true })).toBeVisible();
            expect(await countOutboxEntries(page)).toBe(0);
            await page.context().setOffline(false);
            await expect(queue).toBeEnabled();
            await expect(replace).toBeEnabled();
            expect(writes).toEqual([]);
          }
          await replace.scrollIntoViewIfNeeded();
          const rect = await replace.boundingBox();
          expect(rect?.x).toBeGreaterThanOrEqual(0);
          expect((rect?.x ?? 0) + (rect?.width ?? 0)).toBeLessThanOrEqual(width);
          await page.screenshot({ path: info.outputPath("choices.png") });
          if (mode === "delivery-status") {
            const messagesPath = `/${room}/messages`;
            const statusPath = `/${room}/delivery-status`;
            const posts: string[] = [];
            page.on("request", (request) => {
              if (request.method() !== "POST") return;
              const path = new URL(request.url()).pathname;
              if (path.startsWith(`/api/${room}/`))
                posts.push(path.slice(path.lastIndexOf("/") + 1));
            });
            type QueueAck = { queued?: boolean; queueItem?: { queueId?: string } };
            const upstreamAcks: { status: number; ack: QueueAck }[] = [];
            hook = async (ctx) => {
              if (ctx.method !== "POST" || ctx.pathname !== `/api${messagesPath}`) return undefined;
              if (upstreamAcks.length > 0) return undefined;
              const original = await ctx.forward();
              upstreamAcks.push({ status: original.status, ack: original.json<QueueAck>() });
              return {
                status: 409,
                json: {
                  error: {
                    code: "room_queue_launch_uncertain",
                    state: "unknown",
                    message: "접수 응답을 확인할 수 없습니다.",
                  },
                },
              };
            };
            const sent = page.waitForRequest(
              (req) => req.method() === "POST" && req.url().endsWith(messagesPath),
            );
            await page.getByRole("button", { name: "대기열에 추가" }).click();
            const payload = (await sent).postDataJSON();
            expect(payload.roomSendScope).toBe(initial.roomSendScope);
            expect(payload.clientMessageId).toBeTruthy();
            const recheck = page.getByTestId("room-composer-recheck-btn");
            await expect(recheck).toBeEnabled();
            expect(upstreamAcks).toHaveLength(1);
            expect(upstreamAcks[0]?.status).toBe(200);
            expect(upstreamAcks[0]?.ack.queued).toBe(true);
            expect(upstreamAcks[0]?.ack.queueItem?.queueId).toBeTruthy();
            await expect.poll(() => countOutboxEntries(page)).toBe(1);
            await page.reload();
            await expect(recheck).toBeEnabled();
            const check = async (expected: "reserved" | "accepted") => {
              const status = page.waitForResponse(
                (res) => res.request().method() === "POST" && res.url().endsWith(statusPath),
              );
              await recheck.click();
              const response = await status;
              expect(response.request().postDataJSON()).toEqual({
                roomSendScope: initial.roomSendScope,
                clientMessageId: payload.clientMessageId,
              });
              expect(response.status()).toBe(200);
              expect(await response.json()).toEqual({ status: expected });
            };
            await check("reserved");
            await expect(recheck).toBeEnabled();
            await expect(page.getByTestId("room-composer-retry-btn")).toHaveCount(0);
            await expect(page.getByTestId("room-delivery-confirm")).toHaveCount(0);
            await expect(input).toBeDisabled();
            await expectComposerValue(input, "두 번째 요청");
            await expect(page.getByText("second.txt", { exact: true })).toBeVisible();
            const queued = await api(room);
            expect([queued.queuedCount, queued.messages]).toEqual([1, initial.messages]);
            expect(readFileSync(marker, "utf8")).toBe("A");
            await page.screenshot({ path: info.outputPath("reserved.png") });
            writeFileSync(`${marker}.release`, "ok");
            await expect.poll(() => readFileSync(marker, "utf8")).toBe("AB");
            await expect.poll(async () => (await api(room)).state).toBe("COMPLETED");
            await check("accepted");
            await expect(recheck).toHaveCount(0);
            await expect(input).toBeEnabled();
            await expectComposerValue(input, "");
            await expect.poll(() => countOutboxEntries(page)).toBe(0);
            await expect(page.getByTestId("room-thread-view")).toContainText("BETA_DONE");
            const messages = (await api(room)).messages as {
              content: string;
              senderRole: string;
            }[];
            expect(messages.filter((m) => m.senderRole === "user").map((m) => m.content)).toEqual([
              "첫 번째 요청",
              "두 번째 요청\n\n[첨부: second.txt]",
            ]);
            expect(posts).toEqual(["messages", "delivery-status", "delivery-status"]);
            expect(readFileSync(marker, "utf8")).toBe("AB");
            await page.screenshot({ path: info.outputPath("accepted.png") });
            return;
          }
          ackProxy?.armDropOnce(`/${room}/messages`);
          if (mode === "steer") await input.press("Enter");
          else if (mode === "queue")
            await page.getByRole("button", { name: "대기열에 추가" }).click();
          else await replace.click();
          const retry = page.getByRole("button", { name: "같은 요청 다시 보내기" });
          await expect(retry).toBeEnabled();
          await expectComposerValue(input, "두 번째 요청");
          await expect(input).toBeDisabled();
          const dropped = ackProxy?.getDropped();
          expect(dropped?.firstId).toBeTruthy();
          expect(JSON.parse(dropped?.requestBody ?? "").roomSendScope).toBe(initial.roomSendScope);
          if (width === 390) {
            await page.reload();
            await expect(retry).toBeEnabled();
            await expectComposerValue(input, "두 번째 요청");
            await expect(page.getByText("second.txt", { exact: true })).toBeVisible();
          }
          await retry.scrollIntoViewIfNeeded();
          await page.screenshot({ path: info.outputPath("retry.png") });
          const pending = page.waitForResponse(
            (r) => r.request().method() === "POST" && r.url().endsWith(`/${room}/messages`),
          );
          await retry.click();
          const response = await pending;
          expect(response.request().postData()).toBe(dropped?.requestBody);
          expect(response.request().postDataJSON().clientMessageId).toBeTruthy();
          expect(response.status(), await response.text()).toBe(200);
          expect(response.request().postDataJSON().sendMode).toBe(mode);
          const ack = await response.json();
          expect(ack.duplicate).toBe(true);
          expect(ack.queueItem?.queueId ?? ack.message?.messageId).toBe(dropped?.firstId);
          expect(ack.queued).toBe(mode === "queue");
          expect(ack.steered).toBe(mode === "steer");
          if (mode === "stop_and_send") {
            expect(ack.activeChainId).not.toBe(initial.activeChainId);
            await expect(page.getByText("이전 답변을 중단하고 새 요청을 보냈어요.")).toBeVisible();
            await assertCancelled();
          } else {
            expect(ack.activeChainId).toBe(initial.activeChainId);
            if (mode === "queue") {
              await expect(page.getByText("대기열에 추가했어요.")).toBeVisible();
              const queued = await api(room);
              expect([queued.queuedCount, queued.messages]).toEqual([1, initial.messages]);
            }
            expect(readFileSync(marker, "utf8")).toBe("A");
            writeFileSync(`${marker}.release`, "ok");
          }
          const expected = mode === "stop_and_send" ? ["beta-bot"] : members;
          await expect
            .poll(async () => {
              const current = await api(room);
              return [
                current.state,
                current.messages
                  .map((m: { senderBotId: string | null }) => m.senderBotId)
                  .filter(Boolean),
              ];
            })
            .toEqual(["COMPLETED", expected]);
          const messages = (await api(room)).messages as { content: string; senderRole: string }[];
          expect(messages.filter((m) => m.senderRole === "user").map((m) => m.content)).toEqual([
            "첫 번째 요청",
            "두 번째 요청\n\n[첨부: second.txt]",
          ]);
          expect(readFileSync(marker, "utf8")).toBe("AB");
          const uploads = readdirSync(server.home, { recursive: true, withFileTypes: true }).filter(
            (entry) => entry.isFile() && entry.parentPath.includes("chat-attachments"),
          );
          expect(uploads).toHaveLength(1);
          const uploaded = uploads[0];
          if (!uploaded) throw new Error("expected uploaded attachment");
          expect(readFileSync(join(uploaded.parentPath, uploaded.name), "utf8")).toBe(
            "second bytes",
          );
          expect(existsSync(`${marker}.finished`)).toBe(mode !== "stop_and_send");
          if (mode === "queue") expect(existsSync(`${marker}.early`)).toBe(false);
          const view = page.getByTestId("room-thread-view");
          await expect(view).toContainText("BETA_DONE");
          if (mode === "stop_and_send") await expect(view).not.toContainText("ALPHA_DONE");
          else await expect(view).toContainText("ALPHA_DONE");
          await expect.poll(() => countOutboxEntries(page)).toBe(0);
          await page.screenshot({ path: info.outputPath("completed.png") });
        } finally {
          hook = undefined;
          await ackProxy?.stop();
          await hookProxy?.close();
        }
      } finally {
        await server.stop();
      }
    });
  }
}
