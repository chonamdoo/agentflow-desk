import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

interface HoldStub {
  bin: string;
  log: string;
  dir: string;
}

interface SessionSnapshot {
  turns: { id: string; status: string; startedAt: string }[];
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
    'import { appendFileSync, existsSync } from "node:fs";',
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

async function reconnect(context: BrowserContext, page: Page) {
  const healthy = page.waitForResponse(
    (res) => new URL(res.url()).pathname === "/api/health" && res.ok(),
    { timeout: 15_000 },
  );
  await context.setOffline(false);
  await healthy;
}

async function api<T>(
  page: Page,
  server: E2eServer,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function startHeldSession(page: Page, server: E2eServer, text: string): Promise<string> {
  await page.goto(server.launchUrl);
  await api(page, server, "POST", "/setup/complete", {});
  const created = await api<{ project: { id: string } }>(page, server, "POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const started = await api<{ status: string; sessionId: string }>(
    page,
    server,
    "POST",
    "/sessions",
    { projectId: created.project.id, provider: "codex", purpose: "C03 queue", input: { text } },
  );
  expect(started.status).toBe("started");
  return started.sessionId;
}

async function serverTurns(page: Page, server: E2eServer, sessionId: string) {
  const snap = await api<SessionSnapshot>(page, server, "GET", `/sessions/${sessionId}/snapshot`);
  return snap.turns
    .slice()
    .sort((a, b) => a.startedAt.localeCompare(b.startedAt))
    .map((turn) => {
      const user = snap.items.find((i) => i.turnId === turn.id && i.item.kind === "user_message");
      return { text: user?.item.input?.text ?? "", status: turn.status };
    });
}

function trackRequests(page: Page) {
  const sends: string[] = [];
  const interrupts: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "POST") return;
    if (SEND_URL.test(req.url())) sends.push(req.postData() ?? "");
    if (INTERRUPT_URL.test(req.url())) interrupts.push(req.url());
  });
  return { sends, interrupts };
}

async function openScreen(
  context: BrowserContext,
  server: E2eServer,
  sessionId: string,
): Promise<Page> {
  const page = await context.newPage();
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/sessions/${sessionId}`);
  return page;
}

const composer = (page: Page) => page.getByLabel(/^(Message|메시지)$/);
const stopButton = (page: Page) => page.getByRole("button", { name: /^(답변 멈추기|Stop)$/ });

async function pressSend(page: Page) {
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

test("C03 #822 two screens on one session: offline screen sends nothing, each explicit send runs once in order, and a cross-screen cancel stops the provider run with nothing revived", async ({
  browser,
}) => {
  const { server, stub } = await startHoldServer();
  const contextA = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const contextB = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });

  try {
    const setup = await contextA.newPage();
    const sessionId = await startHeldSession(setup, server, "q822-t0-hold first turn");
    await setup.close();

    const pageA = await openScreen(contextA, server, sessionId);
    const pageB = await openScreen(contextB, server, sessionId);
    const reqA = trackRequests(pageA);
    const reqB = trackRequests(pageB);
    await expect(stopButton(pageA)).toBeVisible({ timeout: 30_000 });
    await expect(stopButton(pageB)).toBeVisible({ timeout: 30_000 });

    await test.step("screen A offline: Enter sends nothing and screen B sees nothing", async () => {
      await contextA.setOffline(true);
      await submitOffline(pageA, "q822-t1 from screen A");
      await expect(composer(pageA)).toHaveValue("q822-t1 from screen A");
      expect(reqA.sends).toHaveLength(0);
      await reconnect(contextA, pageA);
      expect(reqA.sends).toHaveLength(0);
      expect(reqB.sends).toHaveLength(0);
      await expect(composer(pageA)).toHaveValue("q822-t1 from screen A");
      await expect(pageB.getByText("q822-t1 from screen A")).toHaveCount(0);
      await expect
        .poll(() => serverTurns(pageA, server, sessionId))
        .toEqual([{ text: "q822-t0-hold first turn", status: "running" }]);
    });

    await test.step("explicit sends from both screens queue once each, in send order", async () => {
      await pressSend(pageA);
      await expect.poll(() => reqA.sends.length).toBe(1);
      await expect(pageB.getByText("q822-t1 from screen A")).toHaveCount(1, { timeout: 15_000 });
      await submit(pageB, "q822-t2 from screen B");
      await expect.poll(() => reqB.sends.length).toBe(1);
      await expect(pageA.getByText("q822-t2 from screen B")).toHaveCount(1, { timeout: 15_000 });
      await expect
        .poll(() => serverTurns(pageA, server, sessionId))
        .toEqual([
          { text: "q822-t0-hold first turn", status: "running" },
          { text: "q822-t1 from screen A", status: "queued" },
          { text: "q822-t2 from screen B", status: "queued" },
        ]);
    });

    await test.step("releasing the held turn drains the queue in order on both screens", async () => {
      release(stub, "q822-t0-hold");
      for (const page of [pageA, pageB]) {
        await expect(page.getByText("reply q822-t2")).toHaveCount(1, { timeout: 30_000 });
        await expect(page.getByText("reply q822-t1")).toHaveCount(1);
        await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
      }
      await expect.poll(() => providerRuns(stub)).toEqual(["q822-t0-hold", "q822-t1", "q822-t2"]);
      await expect
        .poll(() => serverTurns(pageA, server, sessionId))
        .toEqual([
          { text: "q822-t0-hold first turn", status: "completed" },
          { text: "q822-t1 from screen A", status: "completed" },
          { text: "q822-t2 from screen B", status: "completed" },
        ]);
    });

    await test.step("screen B cancels screen A's turn after reconnecting; the provider run stops and nothing revives", async () => {
      await submit(pageA, "q822-t3-hold from screen A");
      await expect.poll(() => reqA.sends.length).toBe(2);
      await expect(stopButton(pageB)).toBeVisible({ timeout: 30_000 });
      await contextB.setOffline(true);
      await stopButton(pageB).click();
      expect(reqB.interrupts).toHaveLength(0);
      await reconnect(contextB, pageB);
      expect(reqB.interrupts).toHaveLength(0);
      await stopButton(pageB).click();
      await expect.poll(() => reqB.interrupts.length).toBe(1);
      for (const page of [pageA, pageB]) {
        await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
      }
      release(stub, "q822-t3-hold");
      await pageA.waitForTimeout(2000);
      expect(providerLog(stub)).not.toContain("done q822-t3-hold");
      for (const page of [pageA, pageB]) {
        await expect(page.getByText("reply q822-t3-hold")).toHaveCount(0);
        await expect(stopButton(page)).toHaveCount(0);
      }
      expect(reqA.interrupts).toHaveLength(0);
      expect(reqA.sends).toHaveLength(2);
      expect(reqB.sends).toHaveLength(1);
      await expect
        .poll(() => providerRuns(stub))
        .toEqual(["q822-t0-hold", "q822-t1", "q822-t2", "q822-t3-hold"]);
      expect((await serverTurns(pageA, server, sessionId)).at(-1)).toEqual({
        text: "q822-t3-hold from screen A",
        status: "interrupted",
      });
    });
  } finally {
    release(stub, "all");
    await contextA.close();
    await contextB.close();
    await server.stop();
  }
});

test("C03 #822 queue order after cancel and reconnect: cancelled queued turns never run and later sends run once each in FIFO order", async ({
  browser,
}) => {
  const { server, stub } = await startHoldServer();
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });

  try {
    const setup = await context.newPage();
    const sessionId = await startHeldSession(setup, server, "q822-b0-hold first turn");
    await setup.close();
    const page = await openScreen(context, server, sessionId);
    const req = trackRequests(page);
    await expect(stopButton(page)).toBeVisible({ timeout: 30_000 });

    await test.step("queue two messages behind the held turn", async () => {
      await submit(page, "q822-b1 queued one");
      await expect.poll(() => req.sends.length).toBe(1);
      await submit(page, "q822-b2 queued two");
      await expect.poll(() => req.sends.length).toBe(2);
      await expect
        .poll(() => serverTurns(page, server, sessionId))
        .toEqual([
          { text: "q822-b0-hold first turn", status: "running" },
          { text: "q822-b1 queued one", status: "queued" },
          { text: "q822-b2 queued two", status: "queued" },
        ]);
    });

    await test.step("offline Stop sends nothing, and reconnecting sends nothing", async () => {
      await context.setOffline(true);
      await stopButton(page).click();
      expect(req.interrupts).toHaveLength(0);
      await reconnect(context, page);
      expect(req.interrupts).toHaveLength(0);
      expect(req.sends).toHaveLength(2);
      await expect
        .poll(() => serverTurns(page, server, sessionId))
        .toEqual([
          { text: "q822-b0-hold first turn", status: "running" },
          { text: "q822-b1 queued one", status: "queued" },
          { text: "q822-b2 queued two", status: "queued" },
        ]);
    });

    await test.step("an explicit Stop stops the running provider and cancels the queued turns without running them", async () => {
      await stopButton(page).click();
      await expect.poll(() => req.interrupts.length).toBe(1);
      await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
      release(stub, "q822-b0-hold");
      await page.waitForTimeout(2000);
      expect(providerLog(stub)).toEqual(["q822-b0-hold"]);
      await expect
        .poll(() => serverTurns(page, server, sessionId))
        .toEqual([
          { text: "q822-b0-hold first turn", status: "interrupted" },
          { text: "q822-b1 queued one", status: "interrupted" },
          { text: "q822-b2 queued two", status: "interrupted" },
        ]);
      expect(providerRuns(stub)).toEqual(["q822-b0-hold"]);
      await expect(page.getByText("reply q822-b0-hold")).toHaveCount(0);
      await expect(page.getByText("reply q822-b1")).toHaveCount(0);
      await expect(page.getByText("reply q822-b2")).toHaveCount(0);
      expect(req.sends).toHaveLength(2);
    });

    await test.step("an offline retry keeps its draft, and reconnecting does not send it", async () => {
      await context.setOffline(true);
      await submitOffline(page, "q822-b3-hold retry after cancel");
      expect(req.sends).toHaveLength(2);
      await reconnect(context, page);
      expect(req.sends).toHaveLength(2);
      await expect(composer(page)).toHaveValue("q822-b3-hold retry after cancel");
      expect(providerRuns(stub)).toEqual(["q822-b0-hold"]);
    });

    await test.step("the retry and two new messages run once each, in send order", async () => {
      await pressSend(page);
      await expect.poll(() => req.sends.length).toBe(3);
      await expect(stopButton(page)).toBeVisible({ timeout: 30_000 });
      await submit(page, "q822-c1 after retry");
      await expect.poll(() => req.sends.length).toBe(4);
      await submit(page, "q822-c2 after retry");
      await expect.poll(() => req.sends.length).toBe(5);
      release(stub, "q822-b3-hold");
      await expect(page.getByText("reply q822-c2")).toHaveCount(1, { timeout: 30_000 });
      await expect(stopButton(page)).toHaveCount(0, { timeout: 30_000 });
      await expect
        .poll(() => providerRuns(stub))
        .toEqual(["q822-b0-hold", "q822-b3-hold", "q822-c1", "q822-c2"]);
      await expect
        .poll(() => serverTurns(page, server, sessionId))
        .toEqual([
          { text: "q822-b0-hold first turn", status: "interrupted" },
          { text: "q822-b1 queued one", status: "interrupted" },
          { text: "q822-b2 queued two", status: "interrupted" },
          { text: "q822-b3-hold retry after cancel", status: "completed" },
          { text: "q822-c1 after retry", status: "completed" },
          { text: "q822-c2 after retry", status: "completed" },
        ]);
      await expect(page.getByText("reply q822-b3-hold")).toHaveCount(1);
      await expect(page.getByText("reply q822-c1")).toHaveCount(1);
    });
  } finally {
    release(stub, "all");
    await context.close();
    await server.stop();
  }
});
