import { chmodSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, type Page, type Response, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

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

async function listPendingToolApprovals(page: Page, server: E2eServer) {
  const res = await api<{ approvals?: ToolApprovalRow[] }>(
    page,
    server,
    "GET",
    "/tool-approvals?status=pending",
  );
  return res.approvals ?? [];
}

async function readApprovalDiagnostics(
  page: Page,
  server: E2eServer,
  sessionId: string,
  expectedRequestId: string,
) {
  const encodedId = encodeURIComponent(sessionId);
  const snapshot = await api<{
    session?: { id?: string; status?: string; startError?: string | null; cwd?: string };
  }>(page, server, "GET", `/sessions/${encodedId}/snapshot`).catch(() => null);
  const sessionApprovals = await api<{ approvals?: ToolApprovalRow[] }>(
    page,
    server,
    "GET",
    `/sessions/${encodedId}/tool-approvals`,
  ).catch(() => null);
  const pendingApprovals = await listPendingToolApprovals(page, server).catch(() => []);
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
  page: Page,
  server: E2eServer,
  projectId: string,
  text: string,
  tag: string,
  cwd = server.repo,
) {
  const expectedRequestId = `req-notify-${tag}`;
  const created = await api<{ session?: { id: string }; sessionId?: string; id?: string }>(
    page,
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
  await api(page, server, "POST", `/sessions/${encodeURIComponent(sessionId)}/messages`, {
    input: { text: `NOTIFY_APPROVAL_TAG=${tag}`, attachments: [] },
    whenBusy: "queue",
  });
  let toolApproval: ToolApprovalRow | undefined;
  try {
    await expect
      .poll(
        async () => {
          const res = await api<{ approvals?: ToolApprovalRow[] }>(
            page,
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
    const details = await readApprovalDiagnostics(page, server, sessionId, expectedRequestId);
    const reason = err instanceof Error ? err.message : String(err);
    throw new Error(`Pending tool approval mismatch (${details}): ${reason}`);
  }
  if (!toolApproval) throw new Error("no pending tool approval");
  const approvalId = toolApproval.approvalId;
  try {
    await expect
      .poll(
        async () => {
          const pending = await listPendingToolApprovals(page, server);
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
    const details = await readApprovalDiagnostics(page, server, sessionId, expectedRequestId);
    const reason = err instanceof Error ? err.message : String(err);
    throw new Error(`Global pending approval mismatch (${details}): ${reason}`);
  }
  return { sessionId, toolApproval };
}

async function approveTool(
  page: Page,
  server: E2eServer,
  sessionId: string,
  toolApproval: ToolApprovalRow,
) {
  await api(
    page,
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
async function openInbox(page: Page, server: E2eServer) {
  await page.goto(`${server.url}/inbox`);
  await expect(page.getByText("demo-repo", { exact: true }).first()).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.locator("html")).toHaveAttribute("lang", "en");
}

async function withIsolatedServer<T>(
  page: Page,
  run: (ctx: { server: E2eServer; projectId: string; markerDir: string }) => Promise<T>,
): Promise<T> {
  let markerDir = "";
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
    await page.addInitScript(spyOnAudio);
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await api(page, server, "POST", "/setup/complete", {});
    await api(page, server, "PATCH", "/settings", {
      appearance: { language: "en" },
    });
    const created = await api<{ project?: { id: string }; id?: string }>(
      page,
      server,
      "POST",
      "/projects",
      {
        source: { type: "local", path: server.repo },
      },
    );
    const projectId = created.project?.id ?? created.id ?? "";
    expect(projectId).not.toBe("");
    return await run({ server, projectId, markerDir });
  } finally {
    await server.stop();
  }
}

test("an approval chimes, badges the favicon and keeps a sticky toast until resolved", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await withIsolatedServer(page, async ({ server, projectId, markerDir }) => {
    await openInbox(page, server);
    const icon = page.locator('link[rel~="icon"]');
    const toast = page.getByTestId("attention-toast");
    await expect(icon).toHaveAttribute("href", "/favicon.svg");
    await page.keyboard.press("Shift");

    const { sessionId, toolApproval } = await startApproval(
      page,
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
        await approveTool(page, server, sessionId, toolApproval);
        await expect.poll(() => existsSync(markerPath), { timeout: 15_000 }).toBe(true);
        await expect(toast).toHaveCount(0);
        await expect(icon).toHaveAttribute("href", "/favicon.svg");
        await expect(icon).not.toHaveAttribute("data-attention");
        await expect(page).toHaveTitle("AgentFlow");
        const pending = await listPendingToolApprovals(page, server);
        expect(pending.some((row) => row.approvalId === toolApproval.approvalId)).toBe(false);
      });
    } finally {
      await api(page, server, "POST", `/sessions/${encodeURIComponent(sessionId)}/stop`, {}).catch(
        () => undefined,
      );
    }
  });
});

test("Open goes straight to the waiting session", async ({ page }) => {
  test.setTimeout(90_000);
  await withIsolatedServer(page, async ({ server, projectId, markerDir }) => {
    await openInbox(page, server);
    const { sessionId, toolApproval } = await startApproval(
      page,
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
              page,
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
      const pending = await listPendingToolApprovals(page, server);
      expect(pending.some((row) => row.approvalId === toolApproval.approvalId)).toBe(false);
      expect(decisionStatuses).toHaveLength(1);
      expect(decisionStatuses[0]).toBeLessThan(300);
    } finally {
      page.off("response", onResponse);
      await api(page, server, "POST", `/sessions/${encodeURIComponent(sessionId)}/stop`, {}).catch(
        () => undefined,
      );
    }
  });
});

test("existing pending approval on a fresh tab stays silent while a new session still chimes", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await withIsolatedServer(page, async ({ server, projectId, markerDir }) => {
    const sessionIds: string[] = [];
    let freshPage: Page | null = null;
    try {
      const existing = await startApproval(
        page,
        server,
        projectId,
        "Already waiting before tab opens",
        "existing",
      );
      sessionIds.push(existing.sessionId);
      const existingMarker = join(markerDir, "existing.marker");
      expect(existsSync(existingMarker)).toBe(false);

      freshPage = await page.context().newPage();
      await freshPage.addInitScript(spyOnAudio);
      await openInbox(freshPage, server);
      await freshPage.keyboard.press("Shift");

      const freshIcon = freshPage.locator('link[rel~="icon"]');
      const freshToast = freshPage.getByTestId("attention-toast");
      await expect(freshIcon).toHaveAttribute("href", /^data:image\/png;base64,/);
      await expect(freshIcon).toHaveAttribute("data-attention", "waiting");
      await expect(freshPage).toHaveTitle(/^\(\d+\) AgentFlow$/);
      await expect(freshToast).toHaveCount(0);
      expect(await chimeNotes(freshPage)).toBe(0);

      const liveRepoParent = join(server.home, "live-repo-parent");
      mkdirSync(liveRepoParent, { recursive: true });
      const liveRepo = makeTempRepo(liveRepoParent);
      expect(liveRepo).not.toBe(server.repo);
      const liveProject = await api<{ project?: { id: string }; id?: string }>(
        page,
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
        page,
        server,
        liveProjectId,
        "Live approval in isolated session",
        "live",
        liveRepo,
      );
      sessionIds.push(live.sessionId);
      const liveMarker = join(markerDir, "live.marker");
      expect(existsSync(liveMarker)).toBe(false);
      const concurrentPending = await listPendingToolApprovals(page, server);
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

      await expect(freshToast).toBeVisible();
      await expect(freshToast).toHaveAttribute(
        "data-item-id",
        `tool-approval:${live.toolApproval.approvalId}`,
      );
      await expect(freshToast).toContainText("Approval needed");
      await expect(freshToast).toContainText(
        `${live.toolApproval.toolName} (${live.toolApproval.riskLevel})`,
      );
      await expect.poll(() => chimeNotes(freshPage as Page)).toBe(2);

      await approveTool(page, server, existing.sessionId, existing.toolApproval);
      await expect.poll(() => existsSync(existingMarker), { timeout: 15_000 }).toBe(true);
      expect(existsSync(liveMarker)).toBe(false);
      await expect(freshToast).toBeVisible();
      await expect(freshToast).toHaveAttribute(
        "data-item-id",
        `tool-approval:${live.toolApproval.approvalId}`,
      );
      await expect(freshIcon).toHaveAttribute("data-attention", "waiting");

      await approveTool(page, server, live.sessionId, live.toolApproval);
      await expect.poll(() => existsSync(liveMarker), { timeout: 15_000 }).toBe(true);
      await expect(freshToast).toHaveCount(0);
      await expect(freshIcon).toHaveAttribute("href", "/favicon.svg");
      await expect(freshIcon).not.toHaveAttribute("data-attention");
      await expect(freshPage).toHaveTitle("AgentFlow");
      const pending = await listPendingToolApprovals(page, server);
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
        await api(page, server, "POST", `/sessions/${encodeURIComponent(id)}/stop`, {}).catch(
          () => undefined,
        );
      }
    }
  });
});
