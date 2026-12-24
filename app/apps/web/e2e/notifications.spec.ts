import { chmodSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import {
  type APIRequestContext,
  expect,
  type Page,
  type WebSocket as PageSocket,
  type Request,
  type Response,
  test,
} from "@playwright/test";
import {
  type LoopbackProxy,
  type LoopbackProxyOptions,
  type ServerMessageContext,
  startLoopbackProxy,
} from "./support/loopback-proxy";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";
import { dwellUntilElapsed, withRealVisibilityBrowser } from "./support/tab-visibility";

function writeSupervisedClaudeStub(binDir: string, markerDir: string) {
  mkdirSync(binDir, { recursive: true });
  mkdirSync(markerDir, { recursive: true });
  const scriptPath = join(binDir, "stub-claude-notifications.mjs");
  const source = [
    'import { writeFileSync } from "node:fs";',
    'import { join } from "node:path";',
    'import readline from "node:readline";',
    "const args = process.argv.slice(2);",
    'if (args.includes("--version") || args.includes("-v")) { console.log("claude 1.2.3-stub"); process.exit(0); }',
    'if (args[0] === "auth" && args[1] === "status") { console.log(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", subscriptionType: "max", email: "stub@local.test" })); process.exit(0); }',
    `const markerDir = ${JSON.stringify(markerDir)};`,
    'if (args.includes("--permission-prompt-tool") && args.includes("stdio")) {',
    "  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });",
    "  const queue = [];",
    "  let waiter = null;",
    '  rl.on("line", (line) => { if (waiter) { const fn = waiter; waiter = null; fn(line); } else { queue.push(line); } });',
    '  rl.on("close", () => { if (waiter) { const fn = waiter; waiter = null; fn(""); } });',
    "  const nextLine = () => queue.length ? Promise.resolve(queue.shift()) : new Promise((r) => { waiter = r; });",
    "  const askApproval = async (reqId, toolName, input) => {",
    '    process.stdout.write(JSON.stringify({ type: "control_request", request_id: reqId, request: { subtype: "can_use_tool", tool_name: toolName, input } }) + "\\n");',
    "    while (true) {",
    "      const raw = await nextLine();",
    '      if (!raw) return "deny";',
    "      let msg; try { msg = JSON.parse(raw); } catch { continue; }",
    '      if (msg.type === "control_response") {',
    "        const inner = msg.response?.response ?? msg.response ?? {};",
    '        return inner.behavior || "deny";',
    "      }",
    "    }",
    "  };",
    "  (async () => {",
    "    const tagPattern = /NOTIFY_APPROVAL_TAG=([A-Za-z0-9_.-]+)/;",
    '    let match = args.join(" ").match(tagPattern);',
    "    const deadline = Date.now() + 5000;",
    "    while (!match && Date.now() < deadline) {",
    "      const remaining = Math.max(1, deadline - Date.now());",
    '      let raw = "";',
    '      try { raw = await Promise.race([nextLine(), new Promise((r) => setTimeout(() => r(""), remaining))]); } catch {}',
    "      if (!raw) break;",
    "      match = raw.match(tagPattern);",
    "    }",
    '    const tag = match ? match[1] : "default";',
    '    const behavior = await askApproval("req-notify-" + tag, "Bash", { command: "echo notify-" + tag });',
    '    if (behavior === "allow") writeFileSync(join(markerDir, tag + ".marker"), "executed:" + tag);',
    '    const summary = "NOTIFY_OK_" + tag + "_" + behavior;',
    '    console.log(JSON.stringify({ type: "assistant", message: { id: "m-" + tag, model: "claude-sonnet-4-6", content: [{ type: "text", text: summary }] } }));',
    '    console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-notify-" + tag, result: summary }));',
    "    process.exit(0);",
    "  })();",
    "} else {",
    '  console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-notify-std", result: "NOTIFY_OK" }));',
    "}",
  ].join("\n");
  writeFileSync(scriptPath, `${source}\n`, "utf8");
  const claudeBin = join(binDir, "claude");
  writeFileSync(claudeBin, `#!/bin/sh\nexec "${process.execPath}" "${scriptPath}" "$@"\n`, "utf8");
  chmodSync(claudeBin, 0o755);
}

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
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

interface ToolApprovalRow {
  approvalId: string;
  sessionId: string;
  requestId: string;
  toolName: string;
  riskLevel: string;
  actionHash: string;
  status: string;
  decision?: string | null;
  decidedAt?: string | null;
  consumedAt?: string | null;
}

async function listPendingToolApprovals(request: APIRequestContext, server: E2eServer) {
  const res = await api<{ approvals?: ToolApprovalRow[] }>(
    request,
    server,
    "GET",
    "/tool-approvals?status=pending",
  );
  return res.approvals ?? [];
}

async function readApprovalDiagnostics(
  request: APIRequestContext,
  server: E2eServer,
  sessionId: string,
  expectedRequestId: string,
) {
  const encodedId = encodeURIComponent(sessionId);
  const snapshot = await api<{
    session?: { id?: string; status?: string; startError?: string | null; cwd?: string };
  }>(request, server, "GET", `/sessions/${encodedId}/snapshot`).catch(() => null);
  const sessionApprovals = await api<{ approvals?: ToolApprovalRow[] }>(
    request,
    server,
    "GET",
    `/sessions/${encodedId}/tool-approvals`,
  ).catch(() => null);
  const pendingApprovals = await listPendingToolApprovals(request, server).catch(() => []);
  return JSON.stringify({
    sessionId,
    expectedRequestId,
    sessionStatus: snapshot?.session?.status ?? null,
    startError: snapshot?.session?.startError ?? null,
    sessionCwd: snapshot?.session?.cwd ?? null,
    sessionApprovals: (sessionApprovals?.approvals ?? []).map((row) => ({
      approvalId: row.approvalId,
      requestId: row.requestId,
      status: row.status,
    })),
    pendingApprovals: pendingApprovals.map((row) => ({
      approvalId: row.approvalId,
      sessionId: row.sessionId,
      requestId: row.requestId,
      status: row.status,
    })),
  });
}

async function startApproval(
  request: APIRequestContext,
  server: E2eServer,
  projectId: string,
  text: string,
  tag: string,
  cwd = server.repo,
) {
  const expectedRequestId = `req-notify-${tag}`;
  const created = await api<{ session?: { id: string }; sessionId?: string; id?: string }>(
    request,
    server,
    "POST",
    "/sessions",
    {
      projectId,
      role: "worker",
      provider: "claude",
      autonomy: "supervised",
      cwd,
      purpose: text,
      title: text,
      workKey: `task:notify-${tag}-${Date.now()}`,
    },
  );
  const sessionId = created.session?.id ?? created.sessionId ?? created.id ?? "";
  expect(sessionId).not.toBe("");
  await api(request, server, "POST", `/sessions/${encodeURIComponent(sessionId)}/messages`, {
    input: { text: `NOTIFY_APPROVAL_TAG=${tag}`, attachments: [] },
    whenBusy: "queue",
  });
  let toolApproval: ToolApprovalRow | undefined;
  try {
    await expect
      .poll(
        async () => {
          const res = await api<{ approvals?: ToolApprovalRow[] }>(
            request,
            server,
            "GET",
            `/sessions/${encodeURIComponent(sessionId)}/tool-approvals`,
          );
          toolApproval = (res.approvals ?? []).find(
            (row) => row.requestId === expectedRequestId && row.status === "pending",
          );
          return Boolean(toolApproval);
        },
        { timeout: 25_000 },
      )
      .toBe(true);
  } catch (err) {
    const details = await readApprovalDiagnostics(request, server, sessionId, expectedRequestId);
    const reason = err instanceof Error ? err.message : String(err);
    throw new Error(`Pending tool approval mismatch (${details}): ${reason}`);
  }
  if (!toolApproval) throw new Error("no pending tool approval");
  const approvalId = toolApproval.approvalId;
  try {
    await expect
      .poll(
        async () => {
          const pending = await listPendingToolApprovals(request, server);
          return pending.some(
            (row) =>
              row.approvalId === approvalId &&
              row.sessionId === sessionId &&
              row.status === "pending",
          );
        },
        { timeout: 15_000 },
      )
      .toBe(true);
  } catch (err) {
    const details = await readApprovalDiagnostics(request, server, sessionId, expectedRequestId);
    const reason = err instanceof Error ? err.message : String(err);
    throw new Error(`Global pending approval mismatch (${details}): ${reason}`);
  }
  return { sessionId, toolApproval };
}

async function approveTool(
  request: APIRequestContext,
  server: E2eServer,
  sessionId: string,
  toolApproval: ToolApprovalRow,
) {
  await api(
    request,
    server,
    "POST",
    `/sessions/${encodeURIComponent(sessionId)}/tool-approvals/${encodeURIComponent(toolApproval.approvalId)}/decision`,
    {
      decision: "approve",
      actionHash: toolApproval.actionHash,
    },
  );
}

/**
 * Stand in for the Web Audio API: count the notes the chime starts instead of playing sound.
 * Runs in the page before the app loads.
 */
function spyOnAudio() {
  const w = window as unknown as { __chimeNotes: number; AudioContext: unknown };
  w.__chimeNotes = 0;
  const param = () => ({ value: 1, setValueAtTime() {}, exponentialRampToValueAtTime() {} });
  w.AudioContext = class {
    state = "running";
    currentTime = 0;
    destination = {};
    resume() {
      return Promise.resolve();
    }
    createGain() {
      return { gain: param(), connect: (node: unknown) => node };
    }
    createOscillator() {
      return {
        type: "sine",
        frequency: param(),
        connect: (node: unknown) => node,
        start: () => {
          w.__chimeNotes += 1;
        },
        stop() {},
      };
    }
  };
}

const chimeNotes = (page: Page) =>
  page.evaluate(() => (window as unknown as { __chimeNotes: number }).__chimeNotes);

/**
 * Open the inbox and wait for the snapshot (the sidebar lists the project), so the approval
 * started next arrives as a live event rather than being there at load.
 */
async function openInbox(page: Page, server: E2eServer, origin = server.url) {
  await page.goto(`${origin}/inbox`);
  await expect(page.getByText("demo-repo", { exact: true }).first()).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.locator("html")).toHaveAttribute("lang", "en");
}

function isPendingToolApprovalsUrl(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    return (
      parsed.pathname === "/api/tool-approvals" && parsed.searchParams.get("status") === "pending"
    );
  } catch {
    return false;
  }
}

function parseWsFrame(raw: string | Buffer): {
  type?: string;
  events?: {
    type?: string;
    payload?: { approvalId?: string; status?: string };
  }[];
} | null {
  try {
    const text = typeof raw === "string" ? raw : raw.toString("utf8");
    return JSON.parse(text) as {
      type?: string;
      events?: {
        type?: string;
        payload?: { approvalId?: string; status?: string };
      }[];
    };
  } catch {
    return null;
  }
}

function hasRequestedApproval(raw: string | Buffer, expectedApprovalId?: string): boolean {
  const frame = parseWsFrame(raw);
  if (frame?.type !== "events" || !Array.isArray(frame.events)) return false;
  return frame.events.some(
    (event) =>
      event?.type === "session.tool_approval.requested" &&
      event.payload?.status === "pending" &&
      typeof event.payload.approvalId === "string" &&
      event.payload.approvalId.length > 0 &&
      (!expectedApprovalId || event.payload.approvalId === expectedApprovalId),
  );
}

function trackPendingApprovalFetches(page: Page) {
  const inFlight = new Set<Request>();
  const approvalIdsSeen = new Set<string>();
  let responses = 0;
  let lastResponseAt = 0;

  const onRequest = (req: Request) => {
    if (req.method() === "GET" && isPendingToolApprovalsUrl(req.url())) {
      inFlight.add(req);
    }
  };
  const onRequestDone = (req: Request) => {
    inFlight.delete(req);
  };
  const onResponse = (res: Response) => {
    if (
      res.request().method() !== "GET" ||
      !isPendingToolApprovalsUrl(res.url()) ||
      res.status() !== 200
    ) {
      return;
    }
    responses += 1;
    lastResponseAt = Date.now();
    void res
      .json()
      .then((body: { approvals?: ToolApprovalRow[] } | null) => {
        for (const row of body?.approvals ?? []) {
          approvalIdsSeen.add(row.approvalId);
        }
      })
      .catch(() => undefined);
  };

  page.on("request", onRequest);
  page.on("requestfinished", onRequestDone);
  page.on("requestfailed", onRequestDone);
  page.on("response", onResponse);

  return {
    responses: () => responses,
    inFlight: () => inFlight.size,
    lastResponseAt: () => lastResponseAt,
    hasSeenApproval: (approvalId: string) => approvalIdsSeen.has(approvalId),
    stop: () => {
      page.off("request", onRequest);
      page.off("requestfinished", onRequestDone);
      page.off("requestfailed", onRequestDone);
      page.off("response", onResponse);
    },
  };
}

type IsolatedRun = Parameters<typeof withIsolatedServer<void>>[2];

async function withIsolatedServer<T>(
  page: Page,
  request: APIRequestContext,
  run: (ctx: {
    server: E2eServer;
    projectId: string;
    markerDir: string;
    proxy: LoopbackProxy | null;
  }) => Promise<T>,
  opts?: {
    proxyOptions?: Pick<LoopbackProxyOptions, "onRequest" | "onUpgrade" | "onServerMessage">;
  },
): Promise<T> {
  let markerDir = "";
  let proxy: LoopbackProxy | null = null;
  const server = await startE2eServer({
    useAfStub: true,
    builtin: true,
    pinPath: true,
    env: (base, env) => {
      const binDir = join(base, "stub-bin");
      markerDir = join(base, "stub-markers");
      writeSupervisedClaudeStub(binDir, markerDir);
      const filteredEnv = Object.fromEntries(
        Object.entries(env).filter(([k]) => k !== "AFDESK_TEST_PROVIDER_BIN"),
      );
      return {
        ...filteredEnv,
        PATH: `${binDir}${delimiter}${env.PATH ?? "/usr/bin:/bin"}`,
      };
    },
  });
  try {
    if (opts?.proxyOptions) {
      proxy = await startLoopbackProxy({
        target: server.url,
        ...opts.proxyOptions,
      });
    }
    await page.addInitScript(spyOnAudio);
    const launchUrl = proxy ? proxy.rewriteUrl(server.launchUrl) : server.launchUrl;
    await page.goto(launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await api(request, server, "POST", "/setup/complete", {});
    await api(request, server, "PATCH", "/settings", {
      appearance: { language: "en" },
    });
    const created = await api<{ project?: { id: string }; id?: string }>(
      request,
      server,
      "POST",
      "/projects",
      {
        source: { type: "local", path: server.repo },
      },
    );
    const projectId = created.project?.id ?? created.id ?? "";
    expect(projectId).not.toBe("");
    return await run({ server, projectId, markerDir, proxy });
  } finally {
    if (proxy) {
      await proxy.close().catch(() => undefined);
    }
    await server.stop();
  }
}

test("an approval chimes, badges the favicon and keeps a sticky toast until resolved", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  await withIsolatedServer(page, request, async ({ server, projectId, markerDir }) => {
    await openInbox(page, server);
    const icon = page.locator('link[rel~="icon"]');
    const toast = page.getByTestId("attention-toast");
    await expect(icon).toHaveAttribute("href", "/favicon.svg");
    await page.keyboard.press("Shift");

    const { sessionId, toolApproval } = await startApproval(
      request,
      server,
      projectId,
      "Check the cues",
      "cues",
    );
    const markerPath = join(markerDir, "cues.marker");
    expect(existsSync(markerPath)).toBe(false);

    try {
      await test.step("the approval raises a sticky toast, a badged favicon and one chime", async () => {
        await expect(toast).toBeVisible();
        await expect(toast).toHaveAttribute(
          "data-item-id",
          `tool-approval:${toolApproval.approvalId}`,
        );
        await expect(toast).toContainText("Approval needed");
        await expect(toast).toContainText(`${toolApproval.toolName} (${toolApproval.riskLevel})`);
        await expect(toast.getByRole("button", { name: "Open" })).toBeVisible();
        await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
        await expect(icon).toHaveAttribute("data-attention", "waiting");
        await expect.poll(() => chimeNotes(page)).toBe(2);
        await page.screenshot({ path: test.info().outputPath("attention-toast.png") });
      });

      await test.step("in the background the title alternates with the waiting title", async () => {
        await page.evaluate(() => {
          document.hasFocus = () => false;
          window.dispatchEvent(new Event("blur"));
        });
        await expect(page).toHaveTitle(/^\(\d+\) ⏳ Waiting on you · AgentFlow$/);
        await expect(page).toHaveTitle(/^\(\d+\) AgentFlow$/);
        await page.evaluate(() => {
          document.hasFocus = () => true;
          window.dispatchEvent(new Event("focus"));
        });
        await expect(page).toHaveTitle(/^\(\d+\) AgentFlow$/);
      });

      await test.step("resolving it elsewhere dismisses the toast and restores the favicon", async () => {
        await approveTool(request, server, sessionId, toolApproval);
        await expect.poll(() => existsSync(markerPath), { timeout: 15_000 }).toBe(true);
        await expect(toast).toHaveCount(0);
        await expect(icon).toHaveAttribute("href", "/favicon.svg");
        await expect(icon).not.toHaveAttribute("data-attention");
        await expect(page).toHaveTitle("AgentFlow");
        const pending = await listPendingToolApprovals(request, server);
        expect(pending.some((row) => row.approvalId === toolApproval.approvalId)).toBe(false);
      });
    } finally {
      await api(
        request,
        server,
        "POST",
        `/sessions/${encodeURIComponent(sessionId)}/stop`,
        {},
      ).catch(() => undefined);
    }
  });
});

test("a tool approval and a start conflict show one waiting count everywhere", async ({
  page,
  request,
}) => {
  test.setTimeout(120_000);
  await withIsolatedServer(page, request, async ({ server, projectId }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/projects/${projectId}`);
    const sidebar = page.getByTestId("app-sidebar");
    const badge = sidebar.getByTestId("sidebar-inbox-total-badge");
    const statusbar = page.getByTestId("statusbar-needs-you");
    const chip = page.getByTestId("ambient-needs-you");
    const tab = page.getByTestId("mobile-tab-inbox-count");
    const heading = (count: number) =>
      page.getByText(`${count} waiting on you`, { exact: true }).first();
    const expectWide = async (count: number) => {
      await expect(badge).toHaveText(`${count}`);
      await expect(statusbar).toHaveText(new RegExp(` ${count}$`));
      await expect(chip).toHaveText(new RegExp(` ${count}$`));
    };
    await expect(statusbar).toHaveText(/ 0$/);

    const { sessionId, toolApproval } = await startApproval(
      request,
      server,
      projectId,
      "Count the ask",
      "count",
    );
    try {
      await test.step("a tool approval alone counts without a reload", async () => {
        await expectWide(1);
        await expect(page).toHaveTitle("(1) AgentFlow");
      });

      const { session } = await api<{ session: { workKey: string } }>(
        request,
        server,
        "GET",
        `/sessions/${encodeURIComponent(sessionId)}/snapshot`,
      );
      const duplicate = await request.post(`${server.url}/api/sessions`, {
        headers: { authorization: `Bearer ${server.token}` },
        data: {
          projectId,
          role: "worker",
          provider: "claude",
          autonomy: "supervised",
          workKey: session.workKey,
          purpose: "Count the ask again",
          input: { text: "again" },
        },
      });
      expect(duplicate.status(), await duplicate.text()).toBe(409);
      await page.reload();

      await test.step("the list, the wide and narrow sidebars and the phone tab agree", async () => {
        await expectWide(2);
        await page.goto(`${server.url}/inbox`);
        await expect(heading(2)).toBeVisible();
        await expectWide(2);
        await sidebar.getByRole("button", { name: "Collapse sidebar" }).click();
        const rail = page.getByTestId("app-sidebar-rail");
        await expect(rail.getByRole("link", { name: "Confirm" })).toHaveText("2");
        await page.setViewportSize({ width: 390, height: 844 });
        await expect(tab).toHaveText("2");
        await expect(heading(2)).toBeAttached();
      });

      await test.step("deciding each one lowers every count", async () => {
        await approveTool(request, server, sessionId, toolApproval);
        await expect(tab).toHaveText("1");
        await expect(heading(1)).toBeAttached();
        await page.getByTestId("conflict-card").getByRole("button", { name: /Skip/ }).click();
        await expect(tab).toHaveCount(0);
        await page.setViewportSize({ width: 1440, height: 900 });
        const rail = page.getByTestId("app-sidebar-rail");
        await expect(rail.getByRole("link", { name: "Confirm" })).toHaveText("");
        await expect(statusbar).toHaveText(/ 0$/);
        await expect(chip).toHaveCount(0);
      });
    } finally {
      await api(
        request,
        server,
        "POST",
        `/sessions/${encodeURIComponent(sessionId)}/stop`,
        {},
      ).catch(() => undefined);
    }
  });
});

test("Open goes straight to the waiting session", async ({ page, request }) => {
  test.setTimeout(90_000);
  await withIsolatedServer(page, request, async ({ server, projectId, markerDir }) => {
    await openInbox(page, server);
    const { sessionId, toolApproval } = await startApproval(
      request,
      server,
      projectId,
      "Open from the toast",
      "open",
    );
    const markerPath = join(markerDir, "open.marker");
    expect(existsSync(markerPath)).toBe(false);
    const decisionPath = `/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals/${encodeURIComponent(toolApproval.approvalId)}/decision`;
    const decisionStatuses: number[] = [];
    const onResponse = (res: Response) => {
      if (res.request().method() === "POST" && new URL(res.url()).pathname === decisionPath) {
        decisionStatuses.push(res.status());
      }
    };
    page.on("response", onResponse);
    try {
      const toast = page.getByTestId("attention-toast");
      await expect(toast).toHaveAttribute(
        "data-item-id",
        `tool-approval:${toolApproval.approvalId}`,
      );
      await toast.getByRole("button", { name: "Open" }).click();
      await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
      await expect(toast).toHaveCount(0);
      const icon = page.locator('link[rel~="icon"]');
      await expect(icon).toHaveAttribute("data-attention", "waiting");
      const approveBtn = page
        .getByTestId("session-tool-approvals-list")
        .getByTestId(`approval-card-${toolApproval.requestId}`)
        .getByTestId("approval-allow-once-btn");
      await expect(approveBtn).toBeEnabled({ timeout: 15_000 });
      await approveBtn.click();
      await expect.poll(() => existsSync(markerPath), { timeout: 15_000 }).toBe(true);
      await expect(icon).toHaveAttribute("href", "/favicon.svg");
      await expect(icon).not.toHaveAttribute("data-attention");
      await expect(page).toHaveTitle("AgentFlow");
      await expect
        .poll(
          async () => {
            const res = await api<{ approvals?: ToolApprovalRow[] }>(
              request,
              server,
              "GET",
              `/sessions/${encodeURIComponent(sessionId)}/tool-approvals`,
            );
            const matches = (res.approvals ?? []).filter(
              (row) => row.approvalId === toolApproval.approvalId,
            );
            return (
              matches.length === 1 &&
              matches[0]?.decision === "approve" &&
              Boolean(matches[0]?.decidedAt) &&
              (matches[0]?.status === "approved" || matches[0]?.status === "consumed")
            );
          },
          { timeout: 15_000 },
        )
        .toBe(true);
      const pending = await listPendingToolApprovals(request, server);
      expect(pending.some((row) => row.approvalId === toolApproval.approvalId)).toBe(false);
      expect(decisionStatuses).toHaveLength(1);
      expect(decisionStatuses[0]).toBeLessThan(300);
    } finally {
      page.off("response", onResponse);
      await api(
        request,
        server,
        "POST",
        `/sessions/${encodeURIComponent(sessionId)}/stop`,
        {},
      ).catch(() => undefined);
    }
  });
});

test("existing pending approval on a fresh tab stays silent while a new session still chimes", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  await withIsolatedServer(page, request, async ({ server, projectId, markerDir }) => {
    const sessionIds: string[] = [];
    let freshPage: Page | null = null;
    try {
      const existing = await startApproval(
        request,
        server,
        projectId,
        "Already waiting before tab opens",
        "existing",
      );
      sessionIds.push(existing.sessionId);
      const existingMarker = join(markerDir, "existing.marker");
      expect(existsSync(existingMarker)).toBe(false);

      freshPage = await page.context().newPage();
      const freshPendingFetches = trackPendingApprovalFetches(freshPage);
      try {
        await freshPage.addInitScript(spyOnAudio);
        await openInbox(freshPage, server);
        await expect
          .poll(() => freshPendingFetches.responses(), { timeout: 15_000 })
          .toBeGreaterThan(0);
      } finally {
        freshPendingFetches.stop();
      }
      await freshPage.keyboard.press("Shift");

      const freshIcon = freshPage.locator('link[rel~="icon"]');
      const freshToast = freshPage.getByTestId("attention-toast");
      await expect(freshIcon).toHaveAttribute("href", /^data:image\/png;base64,/);
      await expect(freshIcon).toHaveAttribute("data-attention", "waiting");
      await expect(freshPage).toHaveTitle(/^\(\d+\) AgentFlow$/);
      await expect(freshPage).toHaveTitle("(1) AgentFlow");
      await expect(freshToast).toHaveCount(0);
      expect(await chimeNotes(freshPage)).toBe(0);

      await page.bringToFront();
      await freshPage.bringToFront();
      await expect(freshIcon).toHaveAttribute("href", /^data:image\/png;base64,/);
      await expect(freshIcon).toHaveAttribute("data-attention", "waiting");
      await expect(freshPage).toHaveTitle(/^\(\d+\) AgentFlow$/);
      await expect(freshPage).toHaveTitle("(1) AgentFlow");
      await expect(freshToast).toHaveCount(0);
      expect(await chimeNotes(freshPage)).toBe(0);

      const liveRepoParent = join(server.home, "live-repo-parent");
      mkdirSync(liveRepoParent, { recursive: true });
      const liveRepo = makeTempRepo(liveRepoParent);
      expect(liveRepo).not.toBe(server.repo);
      const liveProject = await api<{ project?: { id: string }; id?: string }>(
        request,
        server,
        "POST",
        "/projects",
        {
          source: { type: "local", path: liveRepo },
        },
      );
      const liveProjectId = liveProject.project?.id ?? liveProject.id ?? "";
      expect(liveProjectId).not.toBe("");

      const live = await startApproval(
        request,
        server,
        liveProjectId,
        "Live approval in isolated session",
        "live",
        liveRepo,
      );
      sessionIds.push(live.sessionId);
      const liveMarker = join(markerDir, "live.marker");
      expect(existsSync(liveMarker)).toBe(false);
      const concurrentPending = await listPendingToolApprovals(request, server);
      expect(
        concurrentPending.some(
          (row) =>
            row.approvalId === existing.toolApproval.approvalId &&
            row.sessionId === existing.sessionId,
        ),
      ).toBe(true);
      expect(
        concurrentPending.some(
          (row) =>
            row.approvalId === live.toolApproval.approvalId && row.sessionId === live.sessionId,
        ),
      ).toBe(true);

      await expect(freshToast).toHaveCount(1);
      await expect(freshToast).toBeVisible();
      await expect(freshToast).toHaveAttribute(
        "data-item-id",
        `tool-approval:${live.toolApproval.approvalId}`,
      );
      await expect(freshToast).toContainText("Approval needed");
      await expect(freshToast).toContainText(
        `${live.toolApproval.toolName} (${live.toolApproval.riskLevel})`,
      );
      await expect(freshPage).toHaveTitle("(2) AgentFlow");
      await expect.poll(() => chimeNotes(freshPage as Page)).toBe(2);

      await approveTool(request, server, existing.sessionId, existing.toolApproval);
      await expect.poll(() => existsSync(existingMarker), { timeout: 15_000 }).toBe(true);
      expect(existsSync(liveMarker)).toBe(false);
      await expect(freshToast).toHaveCount(1);
      await expect(freshToast).toBeVisible();
      await expect(freshToast).toHaveAttribute(
        "data-item-id",
        `tool-approval:${live.toolApproval.approvalId}`,
      );
      await expect(freshIcon).toHaveAttribute("data-attention", "waiting");
      await expect(freshPage).toHaveTitle("(1) AgentFlow");

      await approveTool(request, server, live.sessionId, live.toolApproval);
      await expect.poll(() => existsSync(liveMarker), { timeout: 15_000 }).toBe(true);
      await expect(freshToast).toHaveCount(0);
      await expect(freshIcon).toHaveAttribute("href", "/favicon.svg");
      await expect(freshIcon).not.toHaveAttribute("data-attention");
      await expect(freshPage).toHaveTitle("AgentFlow");
      const pending = await listPendingToolApprovals(request, server);
      expect(
        pending.some(
          (row) =>
            row.approvalId === existing.toolApproval.approvalId ||
            row.approvalId === live.toolApproval.approvalId,
        ),
      ).toBe(false);
    } finally {
      if (freshPage) await freshPage.close().catch(() => undefined);
      for (const id of sessionIds) {
        await api(request, server, "POST", `/sessions/${encodeURIComponent(id)}/stop`, {}).catch(
          () => undefined,
        );
      }
    }
  });
});

test("resolving an approval while offline clears stale cues on reconnect and a fresh live request still chimes once", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  let offline = false;
  let proxyRefused = 0;
  let offlineAttempts = 0;
  let opened = 0;
  const liveSockets = new Map<PageSocket, { serial: number; hello: boolean }>();
  const onWebSocket = (ws: PageSocket) => {
    let pathname = "";
    try {
      pathname = new URL(ws.url()).pathname;
    } catch {
      return;
    }
    if (pathname !== "/ws") return;
    if (offline) {
      offlineAttempts += 1;
      return;
    }
    opened += 1;
    const state = { serial: opened, hello: false };
    liveSockets.set(ws, state);
    ws.on("framereceived", ({ payload }) => {
      if (typeof payload !== "string") return;
      try {
        const frame = JSON.parse(payload) as { type?: string };
        if (frame.type === "hello") state.hello = true;
      } catch {
        return;
      }
    });
    ws.on("close", () => liveSockets.delete(ws));
    ws.on("socketerror", () => liveSockets.delete(ws));
  };
  const hasReadySocket = (afterSerial: number) => {
    for (const ws of liveSockets.keys()) {
      if (ws.isClosed()) liveSockets.delete(ws);
    }
    for (const state of liveSockets.values()) {
      if (state.serial > afterSerial && state.hello) return true;
    }
    return false;
  };

  await withIsolatedServer(
    page,
    request,
    async ({ server, projectId, markerDir, proxy }) => {
      expect(proxy).not.toBeNull();
      if (!proxy) throw new Error("missing loopback proxy");
      const sessionIds: string[] = [];
      const pendingFetches = trackPendingApprovalFetches(page);
      page.on("websocket", onWebSocket);
      try {
        await openInbox(page, server, proxy.url);
        await expect.poll(() => hasReadySocket(0), { timeout: 15_000 }).toBe(true);
        const icon = page.locator('link[rel~="icon"]');
        const toast = page.getByTestId("attention-toast");
        await expect(icon).toHaveAttribute("href", "/favicon.svg");
        await page.keyboard.press("Shift");

        const first = await startApproval(
          request,
          server,
          projectId,
          "Resolve while offline",
          "offline",
        );
        sessionIds.push(first.sessionId);
        const firstMarker = join(markerDir, "offline.marker");
        expect(existsSync(firstMarker)).toBe(false);

        await expect(toast).toBeVisible();
        await expect(toast).toHaveAttribute(
          "data-item-id",
          `tool-approval:${first.toolApproval.approvalId}`,
        );
        await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
        await expect(icon).toHaveAttribute("data-attention", "waiting");
        await expect.poll(() => chimeNotes(page)).toBe(2);
        const firstChimeAt = Date.now();

        const refusedBefore = Math.max(proxyRefused, offlineAttempts);
        offline = true;
        await page.context().setOffline(true);
        liveSockets.clear();
        const closedSockets = proxy.closeWebSockets({
          code: 4000,
          reason: "offline",
          match: (pathname) => pathname === "/ws",
        });
        expect(closedSockets).toBeGreaterThan(0);
        await expect
          .poll(() => Math.max(proxyRefused, offlineAttempts), { timeout: 15_000 })
          .toBeGreaterThan(refusedBefore);
        expect(proxy.webSockets((pathname) => pathname === "/ws")).toHaveLength(0);

        await approveTool(request, server, first.sessionId, first.toolApproval);
        await expect.poll(() => existsSync(firstMarker), { timeout: 15_000 }).toBe(true);
        await expect
          .poll(
            async () => {
              const pending = await listPendingToolApprovals(request, server);
              return pending.some((row) => row.approvalId === first.toolApproval.approvalId);
            },
            { timeout: 15_000 },
          )
          .toBe(false);

        await expect(toast).toBeVisible();
        await expect(toast).toHaveAttribute(
          "data-item-id",
          `tool-approval:${first.toolApproval.approvalId}`,
        );
        await expect(icon).toHaveAttribute("data-attention", "waiting");

        const openedBeforeReconnect = opened;
        const pendingResponsesBeforeReconnect = pendingFetches.responses();
        offline = false;
        await page.context().setOffline(false);
        await expect
          .poll(() => hasReadySocket(openedBeforeReconnect), { timeout: 15_000 })
          .toBe(true);
        await expect
          .poll(() => pendingFetches.responses(), { timeout: 15_000 })
          .toBeGreaterThan(pendingResponsesBeforeReconnect);

        await expect(toast).toHaveCount(0, { timeout: 15_000 });
        await expect(icon).toHaveAttribute("href", "/favicon.svg", { timeout: 15_000 });
        await expect(icon).not.toHaveAttribute("data-attention");
        await expect(page).toHaveTitle("AgentFlow");
        expect(await chimeNotes(page)).toBe(2);

        const remainingDebounceMs = 3_100 - (Date.now() - firstChimeAt);
        if (remainingDebounceMs > 0) {
          await page.waitForTimeout(remainingDebounceMs);
        }

        const second = await startApproval(
          request,
          server,
          projectId,
          "Fresh approval after reconnect",
          "reconnected",
        );
        sessionIds.push(second.sessionId);
        const secondMarker = join(markerDir, "reconnected.marker");
        expect(existsSync(secondMarker)).toBe(false);

        await expect(toast).toBeVisible();
        await expect(toast).toHaveAttribute(
          "data-item-id",
          `tool-approval:${second.toolApproval.approvalId}`,
        );
        await expect(toast).toContainText("Approval needed");
        await expect(toast).toContainText(
          `${second.toolApproval.toolName} (${second.toolApproval.riskLevel})`,
        );
        await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
        await expect(icon).toHaveAttribute("data-attention", "waiting");
        await expect.poll(() => chimeNotes(page)).toBe(4);

        await approveTool(request, server, second.sessionId, second.toolApproval);
        await expect.poll(() => existsSync(secondMarker), { timeout: 15_000 }).toBe(true);
        await expect(toast).toHaveCount(0);
        await expect(icon).toHaveAttribute("href", "/favicon.svg");
        await expect(icon).not.toHaveAttribute("data-attention");
        await expect(page).toHaveTitle("AgentFlow");
        const pending = await listPendingToolApprovals(request, server);
        expect(
          pending.some(
            (row) =>
              row.approvalId === first.toolApproval.approvalId ||
              row.approvalId === second.toolApproval.approvalId,
          ),
        ).toBe(false);
        expect(await chimeNotes(page)).toBe(4);
      } finally {
        page.off("websocket", onWebSocket);
        pendingFetches.stop();
        offline = false;
        await page
          .context()
          .setOffline(false)
          .catch(() => undefined);
        for (const id of sessionIds) {
          await api(request, server, "POST", `/sessions/${encodeURIComponent(id)}/stop`, {}).catch(
            () => undefined,
          );
        }
      }
    },
    {
      proxyOptions: {
        onUpgrade: ({ pathname }) => {
          if (pathname !== "/ws" || !offline) return undefined;
          proxyRefused += 1;
          return { status: 503, reason: "offline" };
        },
      },
    },
  );
});

test("replaying an exact duplicate approval frame keeps a single cue", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  let serverHelloCount = 0;
  const captured: { entry: ServerMessageContext | null } = { entry: null };
  const runWithFrames = (run: IsolatedRun) =>
    withIsolatedServer(page, request, run, {
      proxyOptions: {
        onServerMessage: (message) => {
          if (parseWsFrame(message.text)?.type === "hello") serverHelloCount += 1;
          if (!captured.entry && hasRequestedApproval(message.text)) captured.entry = message;
          return undefined;
        },
      },
    });
  await runWithFrames(async ({ server, projectId, markerDir, proxy }) => {
    const sessionIds: string[] = [];
    const pendingFetches = trackPendingApprovalFetches(page);

    try {
      await openInbox(page, server, proxy?.url);
      await expect.poll(() => serverHelloCount, { timeout: 15_000 }).toBeGreaterThan(0);
      await expect
        .poll(() => pendingFetches.responses() > 0 && pendingFetches.inFlight() === 0, {
          timeout: 15_000,
        })
        .toBe(true);

      const icon = page.locator('link[rel~="icon"]');
      const toast = page.getByTestId("attention-toast");
      await expect(icon).toHaveAttribute("href", "/favicon.svg");
      await page.keyboard.press("Shift");

      const { sessionId, toolApproval } = await startApproval(
        request,
        server,
        projectId,
        "Deduplicate replayed approval",
        "dup",
      );
      sessionIds.push(sessionId);
      const markerPath = join(markerDir, "dup.marker");
      expect(existsSync(markerPath)).toBe(false);

      await expect.poll(() => captured.entry !== null, { timeout: 15_000 }).toBe(true);
      const original = captured.entry;
      expect(original).not.toBeNull();
      if (!original) throw new Error("missing captured approval frame");
      expect(hasRequestedApproval(original.text, toolApproval.approvalId)).toBe(true);
      await expect
        .poll(
          () =>
            pendingFetches.hasSeenApproval(toolApproval.approvalId) &&
            pendingFetches.inFlight() === 0,
          { timeout: 15_000 },
        )
        .toBe(true);

      await expect(toast).toHaveCount(1);
      await expect(toast).toBeVisible();
      await expect(toast).toHaveAttribute(
        "data-item-id",
        `tool-approval:${toolApproval.approvalId}`,
      );
      await expect(toast).toContainText("Approval needed");
      await expect(toast).toContainText(`${toolApproval.toolName} (${toolApproval.riskLevel})`);
      await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
      await expect(icon).toHaveAttribute("data-attention", "waiting");
      await expect(page).toHaveTitle("(1) AgentFlow");
      await expect.poll(() => chimeNotes(page)).toBe(2);

      const responsesBeforeFirstReplay = pendingFetches.responses();
      original.send(original.text);
      await expect
        .poll(
          () =>
            pendingFetches.responses() > responsesBeforeFirstReplay &&
            pendingFetches.inFlight() === 0,
          { timeout: 15_000 },
        )
        .toBe(true);

      await expect(toast).toHaveCount(1);
      await expect(toast).toBeVisible();
      await expect(toast).toHaveAttribute(
        "data-item-id",
        `tool-approval:${toolApproval.approvalId}`,
      );
      await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
      await expect(icon).toHaveAttribute("data-attention", "waiting");
      await expect(page).toHaveTitle("(1) AgentFlow");
      expect(await chimeNotes(page)).toBe(2);

      await toast.getByRole("button", { name: "Dismiss" }).click();
      await expect(toast).toHaveCount(0);

      const responsesBeforeSecondReplay = pendingFetches.responses();
      original.send(original.text);
      await expect
        .poll(
          () =>
            pendingFetches.responses() > responsesBeforeSecondReplay &&
            pendingFetches.inFlight() === 0,
          { timeout: 15_000 },
        )
        .toBe(true);

      await expect(toast).toHaveCount(0);
      await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
      await expect(icon).toHaveAttribute("data-attention", "waiting");
      await expect(page).toHaveTitle("(1) AgentFlow");
      expect(await chimeNotes(page)).toBe(2);

      await approveTool(request, server, sessionId, toolApproval);
      await expect.poll(() => existsSync(markerPath), { timeout: 15_000 }).toBe(true);
      await expect(toast).toHaveCount(0);
      await expect(icon).toHaveAttribute("href", "/favicon.svg");
      await expect(icon).not.toHaveAttribute("data-attention");
      await expect(page).toHaveTitle("AgentFlow");
      const pending = await listPendingToolApprovals(request, server);
      expect(pending.some((row) => row.approvalId === toolApproval.approvalId)).toBe(false);
      expect(await chimeNotes(page)).toBe(2);
    } finally {
      pendingFetches.stop();
      for (const id of sessionIds) {
        await api(request, server, "POST", `/sessions/${encodeURIComponent(id)}/stop`, {}).catch(
          () => undefined,
        );
      }
    }
  });
});

test("hidden tab return reconciles missed approval frames before and after 10s staleTime without repeating chime", async ({
  request,
}) => {
  test.setTimeout(120_000);
  await withRealVisibilityBrowser(async ({ browser, page, hide, reveal }) => {
    let serverHelloCount = 0;
    let suppressApprovalWs = false;
    const isToolApprovalWsFrame = (raw: string | Buffer) => {
      const frame = parseWsFrame(raw);
      if (frame?.type !== "events" || !Array.isArray(frame.events)) return false;
      return frame.events.some(
        (event) =>
          typeof event?.type === "string" && event.type.startsWith("session.tool_approval."),
      );
    };

    const runWithFrames = (run: IsolatedRun) =>
      withIsolatedServer(page, request, run, {
        proxyOptions: {
          onServerMessage: ({ text }) => {
            if (parseWsFrame(text)?.type === "hello") serverHelloCount += 1;
            return suppressApprovalWs && isToolApprovalWsFrame(text) ? "drop" : undefined;
          },
        },
      });
    await runWithFrames(async ({ server, projectId, markerDir, proxy }) => {
      const sessionIds: string[] = [];
      const pendingFetches = trackPendingApprovalFetches(page);

      const readHiddenAttentionState = () =>
        page.evaluate(() => {
          const toasts = Array.from(document.querySelectorAll('[data-testid="attention-toast"]'));
          const toastEl = toasts[0] ?? null;
          const toastStyle = toastEl ? window.getComputedStyle(toastEl) : null;
          const toastRect = toastEl ? toastEl.getBoundingClientRect() : null;
          const toastVisible = Boolean(
            toastEl &&
              toastStyle &&
              toastRect &&
              toastStyle.display !== "none" &&
              toastStyle.visibility !== "hidden" &&
              Number.parseFloat(toastStyle.opacity) > 0 &&
              toastRect.width > 0 &&
              toastRect.height > 0,
          );
          const iconEl = document.querySelector('link[rel~="icon"]');
          return {
            toastCount: toasts.length,
            toastVisible,
            toastItemId: toastEl?.getAttribute("data-item-id") ?? null,
            iconHref: iconEl?.getAttribute("href") ?? null,
            iconAttention: iconEl?.getAttribute("data-attention") ?? null,
          };
        });

      const returnAndAwaitRefetch = async () => {
        const responsesBeforeReturn = pendingFetches.responses();
        const lastResponseBeforeReturn = pendingFetches.lastResponseAt();
        const returnedAt = await reveal();
        await expect
          .poll(
            () =>
              pendingFetches.responses() > responsesBeforeReturn && pendingFetches.inFlight() === 0,
            { timeout: 15_000 },
          )
          .toBe(true);
        return {
          elapsedSinceLastPendingMs: returnedAt - lastResponseBeforeReturn,
          returnedAt,
        };
      };

      try {
        await openInbox(page, server, proxy?.url);
        await expect.poll(() => serverHelloCount, { timeout: 15_000 }).toBeGreaterThan(0);
        await expect
          .poll(() => pendingFetches.responses() > 0 && pendingFetches.inFlight() === 0, {
            timeout: 15_000,
          })
          .toBe(true);

        const isolatedRepoParent = join(server.home, "focus-isolated-repo");
        mkdirSync(isolatedRepoParent, { recursive: true });
        const isolatedRepo = makeTempRepo(isolatedRepoParent);
        expect(isolatedRepo).not.toBe(server.repo);
        const isolatedProject = await api<{ project?: { id: string }; id?: string }>(
          request,
          server,
          "POST",
          "/projects",
          {
            source: { type: "local", path: isolatedRepo },
          },
        );
        const isolatedProjectId = isolatedProject.project?.id ?? isolatedProject.id ?? "";
        expect(isolatedProjectId).not.toBe("");

        const icon = page.locator('link[rel~="icon"]');
        const toast = page.getByTestId("attention-toast");
        await expect(icon).toHaveAttribute("href", "/favicon.svg");
        await page.keyboard.press("Shift");

        const first = await startApproval(
          request,
          server,
          projectId,
          "Resolve while tab is hidden before staleTime",
          "focus-fast-stale",
        );
        sessionIds.push(first.sessionId);
        const firstMarker = join(markerDir, "focus-fast-stale.marker");
        expect(existsSync(firstMarker)).toBe(false);

        await expect(toast).toHaveCount(1);
        await expect(toast).toBeVisible();
        await expect(toast).toHaveAttribute(
          "data-item-id",
          `tool-approval:${first.toolApproval.approvalId}`,
        );
        await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
        await expect(icon).toHaveAttribute("data-attention", "waiting");
        await expect(page).toHaveTitle("(1) AgentFlow");
        await expect.poll(() => chimeNotes(page)).toBe(2);
        await expect
          .poll(
            () =>
              pendingFetches.hasSeenApproval(first.toolApproval.approvalId) &&
              pendingFetches.inFlight() === 0,
            { timeout: 15_000 },
          )
          .toBe(true);

        const helloCountBeforeAway = serverHelloCount;
        suppressApprovalWs = true;
        await hide();

        await approveTool(request, server, first.sessionId, first.toolApproval);
        await expect.poll(() => existsSync(firstMarker), { timeout: 15_000 }).toBe(true);
        await expect
          .poll(
            async () => {
              const pending = await listPendingToolApprovals(request, server);
              return pending.some((row) => row.approvalId === first.toolApproval.approvalId);
            },
            { timeout: 15_000 },
          )
          .toBe(false);

        const staleBeforeFastReturn = await readHiddenAttentionState();
        expect(staleBeforeFastReturn.toastCount).toBe(1);
        expect(staleBeforeFastReturn.toastVisible).toBe(true);
        expect(staleBeforeFastReturn.toastItemId).toBe(
          `tool-approval:${first.toolApproval.approvalId}`,
        );
        expect(staleBeforeFastReturn.iconAttention).toBe("waiting");

        const fastClearReturn = await returnAndAwaitRefetch();
        expect(fastClearReturn.elapsedSinceLastPendingMs).toBeLessThan(10_000);
        expect(serverHelloCount).toBe(helloCountBeforeAway);

        await expect(toast).toHaveCount(0, { timeout: 15_000 });
        await expect(icon).toHaveAttribute("href", "/favicon.svg", { timeout: 15_000 });
        await expect(icon).not.toHaveAttribute("data-attention");
        await expect(page).toHaveTitle("AgentFlow");
        expect(await chimeNotes(page)).toBe(2);

        await hide();

        const second = await startApproval(
          request,
          server,
          isolatedProjectId,
          "Fresh approval created while tab is hidden",
          "focus-fresh",
          isolatedRepo,
        );
        sessionIds.push(second.sessionId);
        const secondMarker = join(markerDir, "focus-fresh.marker");
        expect(existsSync(secondMarker)).toBe(false);

        const beforeFreshReturn = await readHiddenAttentionState();
        expect(beforeFreshReturn.toastCount).toBe(0);
        expect(beforeFreshReturn.iconHref).toBe("/favicon.svg");
        expect(beforeFreshReturn.iconAttention).toBeNull();

        const fastFreshReturn = await returnAndAwaitRefetch();
        expect(fastFreshReturn.elapsedSinceLastPendingMs).toBeLessThan(10_000);
        expect(serverHelloCount).toBe(helloCountBeforeAway);
        await expect
          .poll(() => pendingFetches.hasSeenApproval(second.toolApproval.approvalId), {
            timeout: 15_000,
          })
          .toBe(true);

        await expect(toast).toHaveCount(1);
        await expect(toast).toBeVisible();
        await expect(toast).toHaveAttribute(
          "data-item-id",
          `tool-approval:${second.toolApproval.approvalId}`,
        );
        await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/, { timeout: 15_000 });
        await expect(icon).toHaveAttribute("data-attention", "waiting");
        await expect(page).toHaveTitle("(1) AgentFlow");

        const chimeAfterFreshReturn = await chimeNotes(page);
        expect([2, 4]).toContain(chimeAfterFreshReturn);

        await hide();
        await returnAndAwaitRefetch();
        expect(serverHelloCount).toBe(helloCountBeforeAway);
        await expect(toast).toHaveCount(1);
        await expect(icon).toHaveAttribute("href", /^data:image\/png;base64,/);
        await expect(icon).toHaveAttribute("data-attention", "waiting");
        await expect(page).toHaveTitle("(1) AgentFlow");
        expect(await chimeNotes(page)).toBe(chimeAfterFreshReturn);

        const unauthApiRes = await request.get(`${server.url}/api/tool-approvals?status=pending`);
        expect(unauthApiRes.status()).toBe(401);
        const unauthContext = await browser.newContext();
        try {
          const unauthPage = await unauthContext.newPage();
          const unauthPendingFetches = trackPendingApprovalFetches(unauthPage);
          try {
            await unauthPage.goto(`${server.url}/inbox`, { waitUntil: "domcontentloaded" });
            await expect(
              unauthPage.getByRole("heading", { name: "AgentFlow is locked", exact: true }),
            ).toBeVisible({ timeout: 15_000 });
            expect(unauthPendingFetches.responses()).toBe(0);
            await expect(unauthPage.getByTestId("attention-toast")).toHaveCount(0);
            await expect(unauthPage.locator('link[rel~="icon"][data-attention]')).toHaveCount(0);
            await expect(unauthPage).not.toHaveTitle(/^\(\d+\)/);
          } finally {
            unauthPendingFetches.stop();
            await unauthPage.close().catch(() => undefined);
          }
        } finally {
          await unauthContext.close().catch(() => undefined);
        }

        await reveal();
        await expect.poll(() => pendingFetches.inFlight(), { timeout: 15_000 }).toBe(0);
        await expect(toast).toHaveCount(1);
        await expect(icon).toHaveAttribute("data-attention", "waiting");
        await expect(page).toHaveTitle("(1) AgentFlow");
        expect(await chimeNotes(page)).toBe(chimeAfterFreshReturn);

        const hiddenForSlowAt = await hide();

        await approveTool(request, server, second.sessionId, second.toolApproval);
        await expect.poll(() => existsSync(secondMarker), { timeout: 15_000 }).toBe(true);
        await expect
          .poll(
            async () => {
              const pending = await listPendingToolApprovals(request, server);
              return pending.some((row) => row.approvalId === second.toolApproval.approvalId);
            },
            { timeout: 15_000 },
          )
          .toBe(false);

        const staleBeforeSlowReturn = await readHiddenAttentionState();
        expect(staleBeforeSlowReturn.toastCount).toBe(1);
        expect(staleBeforeSlowReturn.toastVisible).toBe(true);
        expect(staleBeforeSlowReturn.toastItemId).toBe(
          `tool-approval:${second.toolApproval.approvalId}`,
        );
        expect(staleBeforeSlowReturn.iconAttention).toBe("waiting");

        await dwellUntilElapsed(Math.max(hiddenForSlowAt, pendingFetches.lastResponseAt()), 10_500);

        const slowClearReturn = await returnAndAwaitRefetch();
        expect(slowClearReturn.elapsedSinceLastPendingMs).toBeGreaterThan(10_000);
        expect(slowClearReturn.returnedAt - hiddenForSlowAt).toBeGreaterThan(10_000);
        expect(serverHelloCount).toBe(helloCountBeforeAway);

        await expect(toast).toHaveCount(0, { timeout: 15_000 });
        await expect(icon).toHaveAttribute("href", "/favicon.svg", { timeout: 15_000 });
        await expect(icon).not.toHaveAttribute("data-attention");
        await expect(page).toHaveTitle("AgentFlow");
        const pending = await listPendingToolApprovals(request, server);
        expect(
          pending.some(
            (row) =>
              row.approvalId === first.toolApproval.approvalId ||
              row.approvalId === second.toolApproval.approvalId,
          ),
        ).toBe(false);
        expect(await chimeNotes(page)).toBe(chimeAfterFreshReturn);
      } finally {
        suppressApprovalWs = false;
        pendingFetches.stop();
        for (const id of sessionIds) {
          await api(request, server, "POST", `/sessions/${encodeURIComponent(id)}/stop`, {}).catch(
            () => undefined,
          );
        }
      }
    });
  });
});
