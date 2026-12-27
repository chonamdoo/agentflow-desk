import { mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const FAKE_ANDROID_PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAGwAAADwCAYAAADlwoH1AAABbklEQVR42u3RMQ0AAAjAMIxgCf24AQf8JD1mYI2sHv0pTAAmYAIGTMAEDJiACRgwARMwYAImYMAETMCACZiAARMwAQMmYAIGzARgAiZgwARMwIAJmIABEzABAyZgAgZMwAQMmIAJGDABEzBgAiZgwARMwAQMmIAJGDABEzBgAiZgwARMwIAJmIABEzABAyZgAgZMwAQMmIAJmIABEzABAyZgAgZMwAQMmIAJGDABEzBgAiZgwARMwIAJmIABEzABEzBgAiZgwARMwIAJmIABEzABAyZgAgZMwAQMmIAJGDABEzBgAiZgwEwAJmACBkzABAyYgAkYMAETMGACJmDABEzAgAmYgAETMAEDJmACBswIYAImYMAETMCACZiAARMwAQMmYAIGTMAEDJiACRgwARMwYAImYMAETMAEDJiACRgwARMwYAImYMAETMCACZiAARMwAQMmYAIGTMAEDJiACZiAARMwAQMmYAIGTMB0tTByp91nN01CAAAAAElFTkSuQmCC",
  "base64",
);

function installFakeAdb(base: string): string {
  const binDir = join(base, "fake-adb-bin");
  mkdirSync(binDir, { recursive: true });
  const framePath = join(binDir, "frame.png");
  const dumpPath = join(binDir, "dumpsys.txt");
  const adbPath = join(binDir, "adb");
  writeFileSync(framePath, FAKE_ANDROID_PNG);
  writeFileSync(dumpPath, "mDreamingLockscreen=false\n");
  writeFileSync(
    adbPath,
    `#!/bin/sh
if [ "$3" = "exec-out" ]; then
  cat '${framePath.replaceAll("'", "'\\''")}'
  exit 0
fi
if [ "$4" = "dumpsys" ]; then
  cat '${dumpPath.replaceAll("'", "'\\''")}'
  exit 0
fi
exit 0
`,
    { mode: 0o755 },
  );
  return binDir;
}

function buildWsUrl(origin: string, wsPath: string, surfaceId: string, ticket: string): string {
  const base = origin.replace(/\/+$/, "");
  const wsBase = base.replace(/^http:/i, "ws:").replace(/^https:/i, "wss:");
  const parsed = new URL(wsPath, base);
  if (!parsed.searchParams.has("surfaceId")) {
    parsed.searchParams.set("surfaceId", surfaceId);
  }
  parsed.searchParams.set("ticket", ticket);
  return `${wsBase}${parsed.pathname}${parsed.search}`;
}

async function openLiveSurfaceWs(url: string) {
  const queue: Record<string, unknown>[] = [];
  const waiters: Array<(msg: Record<string, unknown>) => void> = [];
  const closeWaiters: Array<(err: Error) => void> = [];
  let closedError: Error | null = null;
  let binaryFrameCount = 0;
  const binaryWaiters: Array<() => void> = [];
  const ws = new WebSocket(url);

  ws.addEventListener("close", (ev) => {
    closedError = new Error(`WS closed (${ev.code}): ${ev.reason || "no reason"}`);
    while (closeWaiters.length > 0) {
      closeWaiters.shift()?.(closedError);
    }
  });

  ws.addEventListener("message", (event) => {
    if (typeof event.data !== "string") {
      binaryFrameCount += 1;
      while (binaryWaiters.length > 0) {
        binaryWaiters.shift()?.();
      }
      return;
    }
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(event.data) as Record<string, unknown>;
    } catch {
      return;
    }
    const waiter = waiters.shift();
    if (waiter) {
      waiter(parsed);
    } else {
      queue.push(parsed);
    }
  });

  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`WS open timeout: ${url}`)), 5000);
    ws.addEventListener(
      "open",
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
    ws.addEventListener(
      "error",
      () => {
        clearTimeout(timer);
        reject(new Error(`WS open error: ${url}`));
      },
      { once: true },
    );
  });

  const nextEvent = (
    predicate: (msg: Record<string, unknown>) => boolean,
    timeoutMs = 5000,
  ): Promise<Record<string, unknown>> =>
    new Promise((resolve, reject) => {
      const deadline = Date.now() + timeoutMs;
      const step = () => {
        while (queue.length > 0) {
          const item = queue.shift();
          if (item && predicate(item)) {
            resolve(item);
            return;
          }
        }
        if (closedError) {
          reject(closedError);
          return;
        }
        const remaining = deadline - Date.now();
        if (remaining <= 0) {
          reject(new Error("Timed out waiting for matching live-surface WS event"));
          return;
        }
        const cleanup = () => {
          clearTimeout(timer);
          const wIdx = waiters.indexOf(onMsg);
          if (wIdx >= 0) waiters.splice(wIdx, 1);
          const cIdx = closeWaiters.indexOf(onClose);
          if (cIdx >= 0) closeWaiters.splice(cIdx, 1);
        };
        const timer = setTimeout(() => {
          cleanup();
          reject(new Error("Timed out waiting for matching live-surface WS event"));
        }, remaining);
        const onClose = (err: Error) => {
          cleanup();
          reject(err);
        };
        const onMsg = (msg: Record<string, unknown>) => {
          cleanup();
          if (predicate(msg)) {
            resolve(msg);
          } else {
            step();
          }
        };
        waiters.push(onMsg);
        closeWaiters.push(onClose);
      };
      step();
    });

  const nextBinaryFrame = (timeoutMs = 5000): Promise<void> =>
    new Promise((resolve, reject) => {
      if (binaryFrameCount > 0) {
        resolve();
        return;
      }
      if (closedError) {
        reject(closedError);
        return;
      }
      const timer = setTimeout(() => {
        const idx = binaryWaiters.indexOf(onFrame);
        if (idx >= 0) binaryWaiters.splice(idx, 1);
        reject(new Error("Timed out waiting for live-surface binary frame"));
      }, timeoutMs);
      const onFrame = () => {
        clearTimeout(timer);
        resolve();
      };
      binaryWaiters.push(onFrame);
    });

  return {
    send(payload: Record<string, unknown>) {
      ws.send(JSON.stringify(payload));
    },
    nextEvent,
    nextBinaryFrame,
    close() {
      ws.close();
    },
  };
}

test("live-surface fail-closed UI, REST, WS control/input roundtrip, and mobile:readonly 403 enforcement against real server", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, serverEnv) => {
      const fakeAdbDir = installFakeAdb(base);
      const currentPath = serverEnv.PATH ?? process.env.PATH ?? "";
      return {
        ...serverEnv,
        PATH: currentPath ? `${fakeAdbDir}${delimiter}${currentPath}` : fakeAdbDir,
      };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const projRes = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(projRes.ok(), await projRes.text()).toBe(true);
    const { project } = await projRes.json();

    const sessRes = await page.request.post(`${server.url}/api/sessions`, {
      headers,
      data: {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "Live surface E2E",
      },
    });
    expect(sessRes.ok(), await sessRes.text()).toBe(true);
    const sessJson = (await sessRes.json()) as { sessionId?: string; session?: { id: string } };
    const sessionId = sessJson.sessionId ?? sessJson.session?.id ?? "";
    expect(sessionId).toBeTruthy();

    const snapshotRes = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapshotRes.status()).toBe(200);
    const snapshotJson = (await snapshotRes.json()) as {
      capabilities?: { schema?: number; items?: Record<string, { state?: string }> };
    };
    const liveSurfaceOpen =
      snapshotJson.capabilities?.schema === 1 &&
      snapshotJson.capabilities?.items?.["live.surface"]?.state === "available";

    const liveSurfaceRequests: string[] = [];
    const pageErrors: string[] = [];
    const unexpectedResponses: string[] = [];
    const consoleErrors: string[] = [];
    page.on("request", (req) => {
      const pathname = new URL(req.url()).pathname;
      if (pathname.includes("/live-surface")) {
        liveSurfaceRequests.push(`${req.method()} ${pathname}`);
      }
    });
    page.on("response", (res) => {
      const pathname = new URL(res.url()).pathname;
      if (res.status() >= 400 && !(res.status() === 409 && pathname.endsWith("/diff"))) {
        unexpectedResponses.push(`${res.status()} ${pathname}`);
      }
    });
    page.on("console", (msg) => {
      if (msg.type() === "error" && !msg.text().includes("409 (Conflict)")) {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);
    await expect(page.getByText("Describe the task.")).toBeVisible();
    await page.waitForTimeout(400);

    if (!liveSurfaceOpen) {
      await expect(page.getByTestId("live-surface-chip")).toHaveCount(0);
      expect(liveSurfaceRequests).toEqual([]);
      expect(unexpectedResponses).toEqual([]);
      expect(pageErrors).toEqual([]);
      expect(consoleErrors).toEqual([]);
    }

    const captureDir = process.env.AF_CAPTURE_LIVE_SURFACE_DIR?.trim();
    if (captureDir) {
      mkdirSync(captureDir, { recursive: true });
      await page.request.patch(`${server.url}/api/settings`, {
        headers,
        data: { appearance: { theme: "system" } },
      });
      for (const theme of ["light", "dark"] as const) {
        await page.emulateMedia({ colorScheme: theme });
        for (const width of [320, 1440] as const) {
          await page.setViewportSize({ width, height: 900 });
          await page.waitForTimeout(150);
          const overflow = await page.evaluate(
            () => document.documentElement.scrollWidth - window.innerWidth,
          );
          expect(overflow).toBe(0);
          await page.screenshot({
            path: join(captureDir, `live-surface-${width}-${theme}.png`),
            fullPage: false,
          });
        }
      }
    }

    const initialList = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers },
    );
    expect(initialList.status()).toBe(200);
    expect((await initialList.json()).surfaces).toEqual([]);

    const createdRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "android", targetId: "avd-pixel-e2e", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(createdRes.status(), await createdRes.text()).toBe(201);
    const surface = (await createdRes.json()) as { surfaceId: string; canControl: boolean };
    expect(surface.surfaceId).toBeTruthy();
    expect(surface.canControl).toBe(true);

    const ticketRes = await page.request.post(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers },
    );
    expect(ticketRes.status(), await ticketRes.text()).toBe(200);
    const ticket = (await ticketRes.json()) as {
      ticket: string;
      wsPath: string;
      ticketScope: string;
      canControl: boolean;
    };
    expect(ticket.ticketScope).toBe("live_surface");
    expect(ticket.canControl).toBe(true);

    const ownerWs = await openLiveSurfaceWs(
      buildWsUrl(server.url, ticket.wsPath, surface.surfaceId, ticket.ticket),
    );
    try {
      ownerWs.send({
        type: "hello",
        surfaceId: surface.surfaceId,
        viewerMode: "expanded",
        maxFps: 15,
      });
      ownerWs.send({ type: "watch", surfaceId: surface.surfaceId });
      const ready = await ownerWs.nextEvent((ev) => ev.type === "ready");
      expect(ready.surfaceId).toBe(surface.surfaceId);
      expect(ready.canControl).toBe(true);
      await ownerWs.nextBinaryFrame(10_000);

      ownerWs.send({
        type: "control.claim",
        requestId: "e2e-claim-1",
        expectedEpoch: Number(ready.controlEpoch ?? 0),
      });
      const changed = await ownerWs.nextEvent((ev) => ev.type === "control.changed");
      expect(changed.controlOwner).toBe("user");
      const epoch = Number(changed.controlEpoch ?? 0);

      ownerWs.send({
        type: "input",
        inputId: "e2e-tap-1",
        controlEpoch: epoch,
        action: { kind: "tap", point: { x: 0.5, y: 0.5 } },
      });
      const inputReply = await ownerWs.nextEvent(
        (ev) => ev.type === "input.ack" && ev.inputId === "e2e-tap-1",
      );
      expect(inputReply.inputId).toBe("e2e-tap-1");
      expect(inputReply.accepted).toBe(true);
    } finally {
      ownerWs.close();
    }

    const pairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.status(), await pairRes.text()).toBe(200);
    const pair = (await pairRes.json()) as { code: string; environmentId: string };
    const exRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: pair.code,
        deviceName: "RO Live Surface",
        platform: "ios",
        env: pair.environmentId,
      },
    });
    expect(exRes.status(), await exRes.text()).toBe(200);
    const ex = (await exRes.json()) as { sessionToken: string; boundHost: string };
    const roHeaders = { authorization: `Bearer ${ex.sessionToken}` };
    const roBase = `http://${ex.boundHost}`;

    const roCreate = await page.request.post(
      `${roBase}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers: roHeaders, data: { kind: "chrome" } },
    );
    expect(roCreate.status()).toBe(403);

    const roDelete = await page.request.delete(
      `${roBase}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}`,
      { headers: roHeaders },
    );
    expect(roDelete.status()).toBe(403);

    const roTicketRes = await page.request.post(
      `${roBase}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers: roHeaders },
    );
    expect(roTicketRes.status()).toBe(200);
    const roTicket = (await roTicketRes.json()) as {
      ticket: string;
      wsPath: string;
      canControl: boolean;
    };
    expect(roTicket.canControl).toBe(false);

    const roWs = await openLiveSurfaceWs(
      buildWsUrl(roBase, roTicket.wsPath, surface.surfaceId, roTicket.ticket),
    );
    try {
      roWs.send({
        type: "hello",
        surfaceId: surface.surfaceId,
        viewerMode: "mobile_single",
        maxFps: 15,
      });
      const roReady = await roWs.nextEvent((ev) => ev.type === "ready");
      expect(roReady.canControl).toBe(false);

      roWs.send({
        type: "control.claim",
        requestId: "e2e-ro-claim",
        expectedEpoch: Number(roReady.controlEpoch ?? 0),
      });
      const roClaimErr = await roWs.nextEvent((ev) => ev.type === "error");
      expect(roClaimErr.code).toBe("forbidden");

      roWs.send({
        type: "input",
        inputId: "e2e-ro-tap",
        controlEpoch: Number(roReady.controlEpoch ?? 0),
        action: { kind: "tap", point: { x: 0.5, y: 0.5 } },
      });
      const roInputErr = await roWs.nextEvent((ev) => ev.type === "error");
      expect(roInputErr.code).toBe("forbidden");
    } finally {
      roWs.close();
    }

    const secondControllerTicket = await page.request.post(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers },
    );
    expect(secondControllerTicket.status()).toBe(200);
    expect((await secondControllerTicket.json()).canControl).toBe(true);

    const delRes = await page.request.delete(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}`,
      { headers },
    );
    expect(delRes.status()).toBe(200);

    await page.waitForTimeout(3000);
    const afterCloseList = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers },
    );
    expect(afterCloseList.status()).toBe(200);
    expect((await afterCloseList.json()).surfaces).toEqual([]);

    const staleTicket = await page.request.post(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers },
    );
    expect(staleTicket.status()).toBe(404);
  } finally {
    await server.stop();
  }
});
