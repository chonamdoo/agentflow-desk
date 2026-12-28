import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  type APIRequestContext,
  type Browser,
  type BrowserContext,
  type BrowserContextOptions,
  expect,
  type Page,
  type WebSocket as PageSocket,
  test,
} from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { type LoopbackProxy, startLoopbackProxy } from "./support/loopback-proxy";
import { type E2eServer, startE2eServer } from "./support/server";

interface HoldStub {
  bin: string;
  log: string;
  dir: string;
}

interface SessionSnapshot {
  turns: { id: string; status: string }[];
  items: { turnId: string; item: { kind: string; input?: { text?: string } } }[];
}

const SEND_URL =
  /\/api\/(orchestration\/projects\/[^/]+\/pm\/messages|sessions\/[^/]+\/(messages|message|send))$/;
const INTERRUPT_URL = /\/api\/sessions\/[^/]+\/interrupt$/;

function writeHoldProviderStub(baseDir: string): HoldStub {
  const log = join(baseDir, "c03-provider-runs.log");
  writeFileSync(log, "");
  const stubScript = join(baseDir, "c03-hold-provider.mjs");
  const source = [
    'import { appendFileSync, existsSync, writeFileSync } from "node:fs";',
    'import { join } from "node:path";',
    `const log = ${JSON.stringify(log)};`,
    `const dir = ${JSON.stringify(baseDir)};`,
    "const args = process.argv.slice(2);",
    'let stdinText = "";',
    'process.stdin.setEncoding("utf8");',
    'process.stdin.on("data", (chunk) => { stdinText += chunk; });',
    'const out = (v) => process.stdout.write(JSON.stringify(v) + "\\n");',
    "const finish = () => {",
    '  const combined = args.join(" ") + " " + stdinText;',
    '  if (!args.includes("exec")) {',
    '    out({ type: "result", subtype: "success", session_id: "e2e-c03q-session", result: "ok" });',
    "    process.exit(0);",
    "  }",
    "  const tags = combined.match(/q822-[a-z0-9]+(?:-hold)?/g) ?? [];",
    '  const tag = tags.length ? tags[tags.length - 1] : "untagged";',
    '  writeFileSync(join(dir, "pid-" + tag), String(process.pid));',
    '  appendFileSync(log, tag + "\\n");',
    '  out({ type: "thread.started", thread_id: "e2e-c03q-thread" });',
    "  const complete = () => {",
    '    appendFileSync(log, "done " + tag + "\\n");',
    '    out({ type: "item.completed", item: { id: "m-" + tag, type: "agent_message", text: "reply " + tag } });',
    '    out({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });',
    "    process.exit(0);",
    "  };",
    '  if (!tag.endsWith("-hold")) return complete();',
    '  out({ type: "item.started", item: { id: "m-" + tag, type: "agent_message", text: "streaming " + tag } });',
    "  const started = Date.now();",
    "  const timer = setInterval(() => {",
    '    const released = existsSync(join(dir, "release-" + tag)) || existsSync(join(dir, "release-all"));',
    "    if (released || Date.now() - started > 55000) {",
    "      clearInterval(timer);",
    "      complete();",
    "    }",
    "  }, 100);",
    "};",
    "if (process.stdin.isTTY) {",
    "  finish();",
    "} else {",
    "  let done = false;",
    "  const once = () => { if (!done) { done = true; finish(); } };",
    '  process.stdin.once("end", once);',
    "  setTimeout(once, 150);",
    "}",
  ].join("\n");
  writeFileSync(stubScript, `${source}\n`, "utf8");
  const bin = join(baseDir, "c03-hold-provider");
  const escaped = [process.execPath, stubScript]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(bin, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return { bin, log, dir: baseDir };
}

async function startHoldServer(): Promise<{ server: E2eServer; stub: HoldStub }> {
  let stub: HoldStub | undefined;
  const server = await startE2eServer({
    legacyFixture: true,
    env: (base, baseEnv) => {
      stub = writeHoldProviderStub(base);
      return { ...baseEnv, AFDESK_TEST_PROVIDER_BIN: stub.bin };
    },
  });
  if (!stub) throw new Error("provider stub was not written");
  return { server, stub };
}

const providerLog = (stub: HoldStub) => readFileSync(stub.log, "utf8").split("\n").filter(Boolean);
const providerRuns = (stub: HoldStub) =>
  providerLog(stub).filter((line) => !line.startsWith("done "));
const release = (stub: HoldStub, tag: string) =>
  writeFileSync(join(stub.dir, `release-${tag}`), "");
const providerAlive = (stub: HoldStub, tag: string) => {
  const pid = readFileSync(join(stub.dir, `pid-${tag}`), "utf8").trim();
  const { status } = spawnSync("ps", ["-p", pid], { stdio: "ignore" });
  if (status === null) throw new Error(`ps -p ${pid} did not run`);
  return status === 0;
};

async function api<T>(
  request: APIRequestContext,
  server: E2eServer,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function startHeldSession(
  request: APIRequestContext,
  server: E2eServer,
  text: string,
): Promise<string> {
  await api(request, server, "POST", "/setup/complete", {});
  const created = await api<{ project: { id: string } }>(request, server, "POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const started = await api<{ status: string; sessionId: string }>(
    request,
    server,
    "POST",
    "/sessions",
    { projectId: created.project.id, provider: "codex", purpose: "C03 queue", input: { text } },
  );
  expect(started.status).toBe("started");
  return started.sessionId;
}

async function serverTurns(request: APIRequestContext, server: E2eServer, sessionId: string) {
  const snap = await api<SessionSnapshot>(
    request,
    server,
    "GET",
    `/sessions/${sessionId}/snapshot`,
  );
  return snap.turns.map((turn) => {
    const user = snap.items.find((i) => i.turnId === turn.id && i.item.kind === "user_message");
    return { text: user?.item.input?.text ?? "", status: turn.status };
  });
}

interface StreamSocket {
  serial: number;
  hello: boolean;
  fromSeq: number | null;
}

interface StreamLink {
  offline: boolean;
  live: Map<PageSocket, StreamSocket>;
  opened: number;
  proxyRefused: number;
  offlineAttempts: number;
}

const STREAM_PATH = "/ws";

const refusedCount = (link: StreamLink) => Math.max(link.proxyRefused, link.offlineAttempts);

function pruneClosed(link: StreamLink) {
  for (const ws of link.live.keys()) {
    if (ws.isClosed()) link.live.delete(ws);
  }
}

function readyFromSeq(link: StreamLink, after: number): number | null {
  pruneClosed(link);
  const sockets = [...link.live.values()];
  const socket = sockets[0];
  if (sockets.length !== 1 || socket === undefined) return null;
  if (socket.serial <= after || !socket.hello || socket.fromSeq === null) return null;
  return socket.fromSeq;
}

interface Screen {
  context: BrowserContext;
  page: Page;
  proxy: LoopbackProxy;
  link: StreamLink;
  sends: string[];
  interrupts: string[];
}

function frameType(message: string | Buffer): { type?: string; fromSeq?: number } {
  if (typeof message !== "string") return {};
  try {
    return JSON.parse(message) as { type?: string; fromSeq?: number };
  } catch {
    return {};
  }
}

async function openScreen(
  context: BrowserContext,
  server: E2eServer,
  sessionId: string,
  proxies: LoopbackProxy[],
): Promise<Screen> {
  const page = await context.newPage();
  const link: StreamLink = {
    offline: false,
    live: new Map(),
    opened: 0,
    proxyRefused: 0,
    offlineAttempts: 0,
  };
  const proxy = await startLoopbackProxy({
    target: server.url,
    onUpgrade: ({ pathname }) => {
      if (pathname !== STREAM_PATH || !link.offline) return undefined;
      link.proxyRefused += 1;
      return { status: 503, reason: "offline" };
    },
  });
  proxies.push(proxy);
  page.on("websocket", (ws) => {
    if (new URL(ws.url()).pathname !== STREAM_PATH) return;
    if (link.offline) {
      link.offlineAttempts += 1;
      return;
    }
    link.opened += 1;
    const socket: StreamSocket = { serial: link.opened, hello: false, fromSeq: null };
    link.live.set(ws, socket);
    ws.on("framereceived", ({ payload }) => {
      if (frameType(payload).type === "hello") socket.hello = true;
    });
    ws.on("framesent", ({ payload }) => {
      const frame = frameType(payload);
      if (
        socket.fromSeq === null &&
        frame.type === "subscribe" &&
        typeof frame.fromSeq === "number"
      ) {
        socket.fromSeq = frame.fromSeq;
      }
    });
    ws.on("close", () => link.live.delete(ws));
    ws.on("socketerror", () => link.live.delete(ws));
  });
  const sends: string[] = [];
  const interrupts: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "POST") return;
    if (SEND_URL.test(req.url())) sends.push(req.postData() ?? "");
    if (INTERRUPT_URL.test(req.url())) interrupts.push(req.url());
  });
  const sessionLaunchUrl = new URL(proxy.rewriteUrl(server.launchUrl));
  sessionLaunchUrl.pathname = `/sessions/${sessionId}`;
  const opened = link.opened;
  await page.goto(sessionLaunchUrl.toString());
  await expect(page).toHaveURL(`${proxy.url}/sessions/${sessionId}`);
  await expect.poll(() => readyFromSeq(link, opened), { timeout: 30_000 }).not.toBeNull();
  return { context, page, proxy, link, sends, interrupts };
}

async function dropStream(screen: Screen) {
  const { link, proxy } = screen;
  pruneClosed(link);
  expect(link.live.size).toBe(1);
  const refused = refusedCount(link);
  link.offline = true;
  await screen.context.setOffline(true);
  link.live.clear();
  proxy.closeWebSockets({
    code: 4000,
    reason: "offline",
    match: (pathname) => pathname === STREAM_PATH,
  });
  await expect.poll(() => refusedCount(link), { timeout: 20_000 }).toBeGreaterThan(refused);
}

async function restoreStream(screen: Screen) {
  const { link, page } = screen;
  const opened = link.opened;
  const healthy = page.waitForResponse(
    (res) => new URL(res.url()).pathname === "/api/health" && res.ok(),
    { timeout: 30_000 },
  );
  link.offline = false;
  await screen.context.setOffline(false);
  await expect.poll(() => readyFromSeq(link, opened), { timeout: 30_000 }).not.toBeNull();
  expect(readyFromSeq(link, opened)).toBeGreaterThan(0);
  await healthy;
  await expect(composer(page)).toBeEditable();
  await page.waitForTimeout(1000);
}

async function newContext(
  browser: Browser,
  contexts: BrowserContext[],
  options: BrowserContextOptions,
): Promise<BrowserContext> {
  const context = await browser.newContext(options);
  contexts.push(context);
  return context;
}

async function closeAll(
  contexts: BrowserContext[],
  proxies: LoopbackProxy[],
  stub: HoldStub,
  server: E2eServer,
) {
  release(stub, "all");
  await Promise.allSettled(contexts.map((context) => context.close()));
  await Promise.allSettled(proxies.map((proxy) => proxy.close()));
  await server.stop();
}

const DESKTOP: BrowserContextOptions = { viewport: { width: 1440, height: 900 } };
const MOBILE: BrowserContextOptions = {
  viewport: { width: 390, height: 844 },
  hasTouch: true,
  isMobile: true,
};

const composer = (page: Page) => page.getByLabel(/^(Message|메시지)$/);
const stopButton = (page: Page) => page.getByRole("button", { name: /^(답변 멈추기|Stop)$/ });
const replies = (page: Page) => page.getByText(/^reply q822-/).allTextContents();
const queuedTray = (page: Page) => page.getByTestId("queued-messages");
const queuedRows = (page: Page) => queuedTray(page).getByTestId("queued-message");

async function expectQueuedRows(page: Page, expected: string[], timeout = 15_000) {
  await expect(queuedTray(page)).toHaveCount(expected.length > 0 ? 1 : 0, { timeout });
  await expect(queuedRows(page)).toHaveCount(expected.length, { timeout });
  if (expected.length > 0) {
    await expect(queuedRows(page).locator("p")).toHaveText(expected, { timeout });
  }
}

async function expectOutsideTrayTexts(
  page: Page,
  markers: string[],
  expected: string[],
  timeout = 15_000,
) {
  await expect
    .poll(
      () =>
        page.evaluate(
          (targets) =>
            Array.from(document.querySelectorAll("body *"))
              .filter((el) => !el.children.length && !el.closest('[data-testid="queued-messages"]'))
              .map((el) => el.textContent?.trim() ?? "")
              .filter((text) => text !== "" && targets.some((target) => text.includes(target))),
          markers,
        ),
      { timeout },
    )
    .toEqual(expected);
}

async function pressSend(page: Page) {
  await expect(composer(page)).toBeEditable();
  await expect(page.locator("[data-composer-submit]")).toBeEnabled();
  await composer(page).press("Enter");
}

async function submit(page: Page, text: string) {
  await composer(page).fill(text);
  await pressSend(page);
}

async function submitOffline(page: Page, text: string) {
  await composer(page).fill(text);
  await composer(page).press("Enter");
}

test("C03 #822 two screens on one session: a dropped stream sends nothing, each explicit send runs once in order on both screens, and a cross-screen cancel stops the provider run with nothing revived", async ({
  browser,
  request,
}) => {
  const { server, stub } = await startHoldServer();
  const contexts: BrowserContext[] = [];
  const proxies: LoopbackProxy[] = [];

  try {
    const contextA = await newContext(browser, contexts, DESKTOP);
    const contextB = await newContext(browser, contexts, MOBILE);
    const sessionId = await startHeldSession(request, server, "q822-t0-hold first turn");

    const a = await openScreen(contextA, server, sessionId, proxies);
    const b = await openScreen(contextB, server, sessionId, proxies);
    await expect.poll(() => providerRuns(stub)).toEqual(["q822-t0-hold"]);
    await expect(stopButton(a.page)).toBeVisible({ timeout: 30_000 });
    await expect(stopButton(b.page)).toBeVisible({ timeout: 30_000 });

    await test.step("screen A loses its stream: Enter sends nothing, and recovery sends nothing", async () => {
      await dropStream(a);
      await submitOffline(a.page, "q822-t1 from screen A");
      await expectComposerValue(composer(a.page), "q822-t1 from screen A");
      await restoreStream(a);
      expect(a.sends).toHaveLength(0);
      expect(b.sends).toHaveLength(0);
      await expectComposerValue(composer(a.page), "q822-t1 from screen A");
      await expect(b.page.getByText("q822-t1 from screen A")).toHaveCount(0);
      expect(await serverTurns(request, server, sessionId)).toEqual([
        { text: "q822-t0-hold first turn", status: "running" },
      ]);
    });

    await test.step("explicit sends from both screens queue once each, in send order", async () => {
      await pressSend(a.page);
      await expect.poll(() => a.sends.length).toBe(1);
      await expectQueuedRows(b.page, ["q822-t1 from screen A"]);
      await expectOutsideTrayTexts(b.page, ["q822-t1 from screen A"], []);
      await submit(b.page, "q822-t2 from screen B");
      await expect.poll(() => b.sends.length).toBe(1);
      for (const screen of [a, b]) {
        await expectQueuedRows(screen.page, ["q822-t1 from screen A", "q822-t2 from screen B"]);
        await expectOutsideTrayTexts(
          screen.page,
          ["q822-t1 from screen A", "q822-t2 from screen B"],
          [],
        );
      }
      await expect
        .poll(() => serverTurns(request, server, sessionId))
        .toEqual([
          { text: "q822-t0-hold first turn", status: "running" },
          { text: "q822-t1 from screen A", status: "queued" },
          { text: "q822-t2 from screen B", status: "queued" },
        ]);
    });

    await test.step("releasing the held turn drains the queue in the same order on both screens", async () => {
      release(stub, "q822-t0-hold");
      for (const screen of [a, b]) {
        await expect
          .poll(() => replies(screen.page), { timeout: 30_000 })
          .toEqual(["reply q822-t0-hold", "reply q822-t1", "reply q822-t2"]);
        await expect(stopButton(screen.page)).toHaveCount(0, { timeout: 30_000 });
        await expectQueuedRows(screen.page, []);
        await expectOutsideTrayTexts(
          screen.page,
          ["q822-t1 from screen A", "q822-t2 from screen B"],
          ["q822-t1 from screen A", "q822-t2 from screen B"],
        );
      }
      expect(providerRuns(stub)).toEqual(["q822-t0-hold", "q822-t1", "q822-t2"]);
      await expect
        .poll(() => serverTurns(request, server, sessionId))
        .toEqual([
          { text: "q822-t0-hold first turn", status: "completed" },
          { text: "q822-t1 from screen A", status: "completed" },
          { text: "q822-t2 from screen B", status: "completed" },
        ]);
    });

    await test.step("screen B cancels screen A's turn after its stream recovers; the provider run stops and nothing revives", async () => {
      await submit(a.page, "q822-t3-hold from screen A");
      await expect.poll(() => a.sends.length).toBe(2);
      await expect.poll(() => providerRuns(stub)).toContain("q822-t3-hold");
      await expect(stopButton(b.page)).toBeVisible({ timeout: 30_000 });
      await dropStream(b);
      await stopButton(b.page).click();
      await restoreStream(b);
      expect(b.interrupts).toHaveLength(0);
      await expect(stopButton(b.page)).toBeVisible();
      await stopButton(b.page).click();
      await expect.poll(() => b.interrupts.length).toBe(1);
      for (const screen of [a, b]) {
        await expect(stopButton(screen.page)).toHaveCount(0, { timeout: 30_000 });
      }
      await expect.poll(() => providerAlive(stub, "q822-t3-hold"), { timeout: 30_000 }).toBe(false);
      release(stub, "q822-t3-hold");
      expect(providerLog(stub)).not.toContain("done q822-t3-hold");
      for (const screen of [a, b]) {
        expect(await replies(screen.page)).toEqual([
          "reply q822-t0-hold",
          "reply q822-t1",
          "reply q822-t2",
        ]);
      }
      await expect
        .poll(() => serverTurns(request, server, sessionId))
        .toEqual([
          { text: "q822-t0-hold first turn", status: "completed" },
          { text: "q822-t1 from screen A", status: "completed" },
          { text: "q822-t2 from screen B", status: "completed" },
          { text: "q822-t3-hold from screen A", status: "interrupted" },
        ]);
    });

    await test.step("after settling, each screen made exactly its own requests", async () => {
      await a.page.waitForTimeout(1500);
      expect(a.sends).toHaveLength(2);
      expect(b.sends).toHaveLength(1);
      expect(a.interrupts).toHaveLength(0);
      expect(b.interrupts).toHaveLength(1);
      expect(providerRuns(stub)).toEqual(["q822-t0-hold", "q822-t1", "q822-t2", "q822-t3-hold"]);
      expect(providerLog(stub)).not.toContain("done q822-t3-hold");
      expect(await serverTurns(request, server, sessionId)).toHaveLength(4);
    });
  } finally {
    await closeAll(contexts, proxies, stub, server);
  }
});

test("C03 #822 queue order after a dropped stream and cancel: cancelled queued turns never run and later sends run once each in FIFO order on both screens", async ({
  browser,
  request,
}) => {
  const { server, stub } = await startHoldServer();
  const contexts: BrowserContext[] = [];
  const proxies: LoopbackProxy[] = [];

  try {
    const context = await newContext(browser, contexts, DESKTOP);
    const observerContext = await newContext(browser, contexts, MOBILE);
    const sessionId = await startHeldSession(request, server, "q822-b0-hold first turn");
    const a = await openScreen(context, server, sessionId, proxies);
    const o = await openScreen(observerContext, server, sessionId, proxies);
    await expect.poll(() => providerRuns(stub)).toEqual(["q822-b0-hold"]);
    await expect(stopButton(a.page)).toBeVisible({ timeout: 30_000 });

    await test.step("queue two messages behind the held turn", async () => {
      await submit(a.page, "q822-b1 queued one");
      await expect.poll(() => a.sends.length).toBe(1);
      await submit(a.page, "q822-b2 queued two");
      await expect.poll(() => a.sends.length).toBe(2);
      await expect
        .poll(() => serverTurns(request, server, sessionId))
        .toEqual([
          { text: "q822-b0-hold first turn", status: "running" },
          { text: "q822-b1 queued one", status: "queued" },
          { text: "q822-b2 queued two", status: "queued" },
        ]);
    });

    await test.step("Stop while the stream is down sends nothing, and recovery sends nothing", async () => {
      await dropStream(a);
      await stopButton(a.page).click();
      await restoreStream(a);
      expect(a.interrupts).toHaveLength(0);
      expect(a.sends).toHaveLength(2);
      expect(await serverTurns(request, server, sessionId)).toEqual([
        { text: "q822-b0-hold first turn", status: "running" },
        { text: "q822-b1 queued one", status: "queued" },
        { text: "q822-b2 queued two", status: "queued" },
      ]);
    });

    await test.step("an explicit Stop stops the running provider and cancels the queued turns without running them", async () => {
      await stopButton(a.page).click();
      await expect.poll(() => a.interrupts.length).toBe(1);
      for (const screen of [a, o]) {
        await expect(stopButton(screen.page)).toHaveCount(0, { timeout: 30_000 });
      }
      await expect.poll(() => providerAlive(stub, "q822-b0-hold"), { timeout: 30_000 }).toBe(false);
      release(stub, "q822-b0-hold");
      expect(providerLog(stub)).toEqual(["q822-b0-hold"]);
      await expect
        .poll(() => serverTurns(request, server, sessionId))
        .toEqual([
          { text: "q822-b0-hold first turn", status: "interrupted" },
          { text: "q822-b1 queued one", status: "interrupted" },
          { text: "q822-b2 queued two", status: "interrupted" },
        ]);
      for (const screen of [a, o]) expect(await replies(screen.page)).toEqual([]);
      expect(a.sends).toHaveLength(2);
    });

    await test.step("a retry typed while the stream is down keeps its draft, and recovery does not send it", async () => {
      await dropStream(a);
      await submitOffline(a.page, "q822-b3-hold retry after cancel");
      await restoreStream(a);
      expect(a.sends).toHaveLength(2);
      await expectComposerValue(composer(a.page), "q822-b3-hold retry after cancel");
      expect(providerLog(stub)).toEqual(["q822-b0-hold"]);
    });

    await test.step("the retry and two new messages run once each, in send order on both screens", async () => {
      await pressSend(a.page);
      await expect.poll(() => a.sends.length).toBe(3);
      await expect.poll(() => providerRuns(stub)).toContain("q822-b3-hold");
      await submit(a.page, "q822-c1 after retry");
      await expect.poll(() => a.sends.length).toBe(4);
      await submit(a.page, "q822-c2 after retry");
      await expect.poll(() => a.sends.length).toBe(5);
      release(stub, "q822-b3-hold");
      for (const screen of [a, o]) {
        await expect
          .poll(() => replies(screen.page), { timeout: 30_000 })
          .toEqual(["reply q822-b3-hold", "reply q822-c1", "reply q822-c2"]);
        await expect(stopButton(screen.page)).toHaveCount(0, { timeout: 30_000 });
      }
      expect(providerRuns(stub)).toEqual(["q822-b0-hold", "q822-b3-hold", "q822-c1", "q822-c2"]);
      await expect
        .poll(() => serverTurns(request, server, sessionId))
        .toEqual([
          { text: "q822-b0-hold first turn", status: "interrupted" },
          { text: "q822-b1 queued one", status: "interrupted" },
          { text: "q822-b2 queued two", status: "interrupted" },
          { text: "q822-b3-hold retry after cancel", status: "completed" },
          { text: "q822-c1 after retry", status: "completed" },
          { text: "q822-c2 after retry", status: "completed" },
        ]);
    });

    await test.step("after settling, no request was repeated", async () => {
      await a.page.waitForTimeout(1500);
      expect(a.sends).toHaveLength(5);
      expect(a.interrupts).toHaveLength(1);
      expect(o.sends).toHaveLength(0);
      expect(o.interrupts).toHaveLength(0);
      expect(providerRuns(stub)).toEqual(["q822-b0-hold", "q822-b3-hold", "q822-c1", "q822-c2"]);
      expect(providerLog(stub)).not.toContain("done q822-b0-hold");
      expect(await serverTurns(request, server, sessionId)).toHaveLength(6);
    });
  } finally {
    await closeAll(contexts, proxies, stub, server);
  }
});
