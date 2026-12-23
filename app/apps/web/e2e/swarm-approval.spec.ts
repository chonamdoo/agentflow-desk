import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import {
  createServer,
  request as httpRequest,
  type IncomingHttpHeaders,
  type Server,
} from "node:http";
import { type AddressInfo, connect as netConnect, type Socket } from "node:net";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

async function startSwarmBatchDelayProxy(
  upstreamUrl: string,
  batchPathPrefix: string,
  opts: {
    isAfterHello: () => boolean;
    onStaleFetchAfterHello: () => void;
    onPostApprovalFetch: () => void;
  },
) {
  const upstream = new URL(upstreamUrl);
  let proxyHost = "";
  let holding = true;
  let releaseGate = () => {};
  const gate = new Promise<void>((resolve) => {
    releaseGate = resolve;
  });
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
    const isBatchList = clientReq.method === "GET" && reqUrl.startsWith(batchPathPrefix);
    if (isBatchList && holding) {
      const startedAfterHello = opts.isAfterHello();
      const upReq = httpRequest(
        {
          hostname: upstream.hostname,
          port: upstream.port,
          method: clientReq.method,
          path: reqUrl,
          headers: rewriteReqHeaders(clientReq.headers),
        },
        (upRes) => {
          const chunks: Buffer[] = [];
          upRes.on("data", (chunk: Buffer) => chunks.push(chunk));
          upRes.on("end", () => {
            const body = Buffer.concat(chunks);
            const headers = rewriteResHeaders(upRes.headers);
            delete headers["transfer-encoding"];
            headers["content-length"] = String(body.length);
            if (startedAfterHello) {
              opts.onStaleFetchAfterHello();
            }
            void gate.then(() => {
              if (clientRes.destroyed) return;
              clientRes.writeHead(upRes.statusCode ?? 200, headers);
              clientRes.end(body);
            });
          });
        },
      );
      upReq.on("error", () => {
        if (!clientRes.headersSent) clientRes.writeHead(502);
        clientRes.end();
      });
      clientReq.pipe(upReq);
      return;
    }

    if (isBatchList && !holding) {
      opts.onPostApprovalFetch();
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
    stopHolding() {
      holding = false;
    },
    releaseStaleFetches() {
      releaseGate();
    },
    async close() {
      holding = false;
      releaseGate();
      for (const socket of sockets) socket.destroy();
      await new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}

function planningProvider(
  sliceRefs: readonly string[] = ["alpha", "beta"],
  workflows: Readonly<Record<string, string>> = {},
) {
  return (base: string, env: NodeJS.ProcessEnv) => {
    const directory = join(base, "providers");
    mkdirSync(directory);
    const path = join(directory, "claude");
    const repo = JSON.stringify(join(base, "demo-repo"));
    const refsJson = JSON.stringify(sliceRefs);
    const workflowsJson = JSON.stringify(workflows);
    writeFileSync(
      path,
      [
        `#!${process.execPath}`,
        "(async () => {",
        'const {readFileSync} = await import("node:fs");',
        'const {execFileSync} = await import("node:child_process");',
        "const args = process.argv.slice(2);",
        "for (const [index, arg] of args.entries()) {",
        '  if (arg !== "--mcp-config") continue;',
        "  const server = JSON.parse(readFileSync(args[index+1])).mcpServers.afdesk_pm;",
        "  if (!server) continue;",
        `  const baseOid = execFileSync("git", ["-C",${repo},"rev-parse","HEAD"],{encoding:"utf8"}).trim();`,
        `  const slices = ${refsJson}.map(ref => ({ref,task:"Update "+ref+" reporting",ownedPaths:[ref+".ts"],acceptanceCommand:"pnpm test",provider:"claude",model:"claude-sonnet-4-5",composition:(${workflowsJson})[ref]}));`,
        '  const response = await fetch(server.url,{method:"POST",headers:{...server.headers,"Content-Type":"application/json"},body:JSON.stringify({jsonrpc:"2.0",id:1,method:"tools/call",params:{name:"plan_slices",arguments:{baseOid,slices}}})});',
        '  if (!(await response.json()).result.structuredContent.ok) throw Error("plan_slices failed");',
        "}",
        'console.log(JSON.stringify({type:"result",subtype:"success",session_id:"swarm-ui",result:"Plan ready"}));',
        "})().catch(e => {console.error(e); process.exitCode = 1});",
      ].join("\n"),
      { mode: 0o755 },
    );
    return {
      ...withClaudeDiscovery(base, env),
      PATH: `${directory}:${env.PATH}`,
      AFDESK_TEST_PROVIDER_BIN: path,
    };
  };
}

function readAfStartCalls(afStateDir: string): string[] {
  return readFileSync(join(afStateDir, "af-calls.jsonl"), "utf8")
    .split("\n")
    .filter((line) => line && JSON.parse(line).cmd === "start");
}

test("owner approves the displayed swarm plan and starts both workers", async ({ page }) => {
  const server = await startE2eServer({ useAfStub: true, env: planningProvider() });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const project = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Swarm review", path: server.repo },
    });
    expect(project.ok()).toBeTruthy();
    const {
      project: { id },
    } = await project.json();
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: { cards: [], runs: [], requests: [] },
          },
        ],
      }),
    );
    const role = await page.request.post(`${server.url}/api/orchestration/projects/${id}/pm`, {
      headers,
      data: { provider: "claude" },
    });
    expect(role.ok()).toBeTruthy();
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${id}/pm`);
    const composer = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await composer.fill("Plan two independent changes");
    await composer.press("Enter");
    const approve = page.getByRole("button", { name: /^(Approve and start|승인하고 시작)$/ });
    await expect(approve).toBeVisible();
    await expect(page.getByText("alpha.ts", { exact: true })).toBeVisible();
    await expect(page.getByText("beta.ts", { exact: true })).toBeVisible();
    await expect(page.getByText("Update alpha reporting", { exact: true })).toBeVisible();
    await expect(page.getByText("Update beta reporting", { exact: true })).toBeVisible();
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(0);
    const batches = await page.request.get(`${server.url}/api/projects/${id}/swarm/batches`, {
      headers,
    });
    const {
      batches: [batch],
    } = await batches.json();
    if (!batch) throw new Error("Expected proposed swarm batch");
    const decision = page.waitForResponse((r) =>
      r.url().endsWith(`/batches/${batch.batchId}/approve`),
    );
    await approve.click();
    const response = await decision;
    expect(response.request().postDataJSON()).toEqual({ planSha: batch.planSha });
    expect(response.ok(), `HTTP ${response.status()}`).toBeTruthy();
    await expect(approve).toHaveCount(0);
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(2);
  } finally {
    await server.stop();
  }
});

test("owner sees the workflow of each change and the approved workflow reaches the start", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: planningProvider(["alpha", "beta"], { alpha: "bugfix" }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Swarm workflow", path: server.repo },
    });
    expect(created.ok()).toBeTruthy();
    const { id } = (await created.json()).project;
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: { cards: [], runs: [], requests: [] },
          },
        ],
      }),
    );
    const role = await page.request.post(`${server.url}/api/orchestration/projects/${id}/pm`, {
      headers,
      data: { provider: "claude" },
    });
    expect(role.ok()).toBeTruthy();
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${id}/pm`);
    const composer = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await composer.fill("Fix alpha as a bug and change beta");
    await composer.press("Enter");

    const workflow = page.getByTestId("swarm-slice-workflow-alpha");
    await expect(workflow).toContainText("버그 수정");
    await expect(workflow).toContainText(/bugfix · [0-9a-f]{12}/);
    await expect(page.getByTestId("swarm-slice-beta")).toBeVisible();
    await expect(page.getByTestId("swarm-slice-workflow-beta")).toHaveCount(0);
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(0);

    const approve = page.getByRole("button", { name: /^(Approve and start|승인하고 시작)$/ });
    await approve.click();
    await expect(approve).toHaveCount(0);
    await expect.poll(() => readAfStartCalls(server.afStateDir).length).toBe(2);
    const starts = readAfStartCalls(server.afStateDir);
    const startOf = (ref: string) =>
      starts.find((line) => line.includes(`Update ${ref} reporting`));
    expect(startOf("alpha")).toMatch(/"--composition","bugfix"/);
    expect(startOf("beta")).toBeDefined();
    expect(startOf("beta")).not.toContain("--composition");
  } finally {
    await server.stop();
  }
});

test("partial failure displays unknown status, requires explicit retry, and preserves existing run IDs", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: planningProvider(["alpha", "beta", "gamma"]),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const project = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Swarm partial retry", path: server.repo },
    });
    expect(project.ok()).toBeTruthy();
    const {
      project: { id },
    } = await project.json();
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: { cards: [], runs: [], requests: [] },
          },
        ],
      }),
    );
    writeFileSync(
      join(server.afStateDir, "swarm-stub-config.json"),
      JSON.stringify({
        realWorktrees: true,
        failStartCalls: [2],
        recordQueuedOnFail: true,
      }),
    );
    const role = await page.request.post(`${server.url}/api/orchestration/projects/${id}/pm`, {
      headers,
      data: { provider: "claude" },
    });
    expect(role.ok()).toBeTruthy();

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${id}/pm`);
    const composer = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await composer.fill("Plan three independent changes");
    await composer.press("Enter");

    const approve = page.getByTestId("swarm-batch-approve");
    await expect(approve).toBeVisible();
    await expect(page.getByText("alpha.ts", { exact: true })).toBeVisible();
    await expect(page.getByText("beta.ts", { exact: true })).toBeVisible();
    await expect(page.getByText("gamma.ts", { exact: true })).toBeVisible();
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(0);

    const listedBefore = await page.request.get(
      `${server.url}/api/projects/${id}/swarm/batches?state=all`,
      { headers },
    );
    expect(listedBefore.ok()).toBeTruthy();
    const {
      batches: [batch],
    } = await listedBefore.json();
    if (!batch) throw new Error("Expected proposed swarm batch");

    const approveResponsePromise = page.waitForResponse((r) =>
      r.url().endsWith(`/batches/${batch.batchId}/approve`),
    );
    await approve.click();
    const approveResponse = await approveResponsePromise;
    expect(approveResponse.request().postDataJSON()).toEqual({ planSha: batch.planSha });
    expect(approveResponse.ok(), `HTTP ${approveResponse.status()}`).toBeTruthy();
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(2);

    const batchCard = page.getByTestId(`swarm-batch-${batch.batchId}`);
    await expect(batchCard).toHaveAttribute("data-batch-state", "partial_failure");
    await expect(approve).toHaveCount(0);
    await expect(page.getByTestId("swarm-unknown-notice")).toBeVisible();
    await expect(page.getByTestId("swarm-slice-beta")).toHaveAttribute(
      "data-slice-status",
      "unknown",
    );
    await expect(page.getByTestId("swarm-slice-retry-beta")).toHaveCount(0);
    await expect(page.getByTestId("swarm-slice-retry-gamma")).toBeVisible();
    await expect(page.getByRole("button", { name: /^(Retry|다시 시도) gamma$/ })).toBeVisible();
    await expect(page.getByTestId("swarm-batch-retry-failed")).toBeVisible();

    const alphaRunIdLocator = page.getByTestId("swarm-slice-run-id-alpha");
    await expect(alphaRunIdLocator).toBeVisible();
    const initialAlphaRunText = (await alphaRunIdLocator.textContent()) ?? "";
    expect(initialAlphaRunText).toContain("0190a1b2-c3d4-7e5f-8a9b-000000000001");

    await page.reload();
    await expect(page.getByTestId(`swarm-batch-${batch.batchId}`)).toHaveAttribute(
      "data-batch-state",
      "partial_failure",
    );
    await expect(page.getByTestId("swarm-slice-beta")).toHaveAttribute(
      "data-slice-status",
      "unknown",
    );
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(2);

    const retryFailedPromise = page.waitForResponse((r) =>
      r.url().endsWith(`/batches/${batch.batchId}/retry`),
    );
    await page.getByTestId("swarm-batch-retry-failed").click();
    const retryFailedResponse = await retryFailedPromise;
    expect(retryFailedResponse.request().postDataJSON()).toEqual({
      planSha: batch.planSha,
      sliceRefs: ["gamma"],
    });
    expect(retryFailedResponse.ok(), `HTTP ${retryFailedResponse.status()}`).toBeTruthy();
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(3);

    await expect(page.getByTestId("swarm-slice-gamma")).toHaveAttribute(
      "data-slice-status",
      "running",
    );
    await expect(page.getByTestId("swarm-slice-run-id-alpha")).toContainText(
      "0190a1b2-c3d4-7e5f-8a9b-000000000001",
    );
    await expect(page.getByTestId("swarm-slice-run-id-gamma")).toContainText(
      "0190a1b2-c3d4-7e5f-8a9b-000000000002",
    );
    await expect(page.getByTestId("swarm-slice-beta")).toHaveAttribute(
      "data-slice-status",
      "unknown",
    );
    await expect(page.getByTestId("swarm-batch-retry-failed")).toHaveCount(0);

    const boardPath = join(server.afStateDir, "board.json");
    const board = JSON.parse(readFileSync(boardPath, "utf8")) as {
      projects: Array<{ id: string; board: { requests?: unknown[] } }>;
    };
    const projectBoard = board.projects.find((entry) => entry.id === id);
    if (!projectBoard) throw new Error("Expected project on stub board");
    projectBoard.board.requests = [];
    writeFileSync(boardPath, JSON.stringify(board));

    await page.getByTestId("swarm-batch-refresh").click();
    await expect(page.getByTestId("swarm-slice-retry-beta")).toBeVisible();
    await expect(page.getByTestId("swarm-slice-beta")).toHaveAttribute(
      "data-slice-status",
      "unknown",
    );
    await expect(page.getByTestId("swarm-batch-retry-failed")).toHaveCount(0);
    const retryBetaButton = page.getByRole("button", { name: /^(Retry|다시 시도) beta$/ });
    await expect(retryBetaButton).toBeEnabled();
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(3);

    const retryBetaPromise = page.waitForResponse((r) =>
      r.url().endsWith(`/batches/${batch.batchId}/retry`),
    );
    await retryBetaButton.click();
    const retryBetaResponse = await retryBetaPromise;
    expect(retryBetaResponse.request().postDataJSON()).toEqual({
      planSha: batch.planSha,
      sliceRefs: ["beta"],
    });
    expect(retryBetaResponse.ok(), `HTTP ${retryBetaResponse.status()}`).toBeTruthy();
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(4);

    await expect(page.getByTestId(`swarm-batch-${batch.batchId}`)).toHaveAttribute(
      "data-batch-state",
      "active",
    );
    await expect(page.getByTestId("swarm-slice-run-id-alpha")).toContainText(
      "0190a1b2-c3d4-7e5f-8a9b-000000000001",
    );
    await expect(page.getByTestId("swarm-slice-run-id-gamma")).toContainText(
      "0190a1b2-c3d4-7e5f-8a9b-000000000002",
    );
    await expect(page.getByTestId("swarm-slice-run-id-beta")).toContainText(
      "0190a1b2-c3d4-7e5f-8a9b-000000000003",
    );

    const finalDetail = await page.request.get(
      `${server.url}/api/projects/${id}/swarm/batches/${batch.batchId}`,
      { headers },
    );
    expect(finalDetail.ok()).toBeTruthy();
    const detailJson = (await finalDetail.json()) as {
      state: string;
      slices: Array<{ ref: string; afRunId: string | null }>;
    };
    expect(detailJson.state).toBe("active");
    const runByRef = new Map(detailJson.slices.map((s) => [s.ref, s.afRunId]));
    expect(runByRef.get("alpha")).toBe("0190a1b2-c3d4-7e5f-8a9b-000000000001");
    expect(runByRef.get("gamma")).toBe("0190a1b2-c3d4-7e5f-8a9b-000000000002");
    expect(runByRef.get("beta")).toBe("0190a1b2-c3d4-7e5f-8a9b-000000000003");
  } finally {
    await server.stop();
  }
});

test("concurrent cross-tab approval during initial fetch converges without re-exposing approve or reject buttons", async ({
  context,
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true, env: planningProvider() });
  let settledTab: Awaited<ReturnType<typeof context.newPage>> | undefined;
  let racingTab: Awaited<ReturnType<typeof context.newPage>> | undefined;
  let proxy: Awaited<ReturnType<typeof startSwarmBatchDelayProxy>> | undefined;
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const project = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Swarm cross-tab review", path: server.repo },
    });
    expect(project.ok()).toBeTruthy();
    const {
      project: { id },
    } = await project.json();
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: { cards: [], runs: [], requests: [] },
          },
        ],
      }),
    );
    writeFileSync(
      join(server.afStateDir, "swarm-stub-config.json"),
      JSON.stringify({ realWorktrees: true }),
    );
    const role = await page.request.post(`${server.url}/api/orchestration/projects/${id}/pm`, {
      headers,
      data: { provider: "claude" },
    });
    expect(role.ok()).toBeTruthy();

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${id}/pm`);
    const composer = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
    await composer.fill("Plan two independent changes");
    await composer.press("Enter");

    const approveTabA = page.getByTestId("swarm-batch-approve");
    await expect(approveTabA).toBeVisible();
    const batchesResponse = await page.request.get(
      `${server.url}/api/projects/${id}/swarm/batches?state=all`,
      { headers },
    );
    expect(batchesResponse.ok()).toBeTruthy();
    const {
      batches: [batch],
    } = await batchesResponse.json();
    if (!batch) throw new Error("Expected proposed swarm batch");

    settledTab = await context.newPage();
    await settledTab.goto(`${server.url}/projects/${id}/pm`);
    await expect(settledTab.getByTestId("swarm-batch-approve")).toBeVisible();

    let wsHelloSeen = false;
    let markWsHello = () => {};
    const wsHelloReady = new Promise<void>((resolve) => {
      markWsHello = resolve;
    });
    let markStaleFetchAfterHello = () => {};
    const staleFetchAfterHelloReady = new Promise<void>((resolve) => {
      markStaleFetchAfterHello = resolve;
    });
    let markPostApprovalFetch = () => {};
    const postApprovalFetchReady = new Promise<void>((resolve) => {
      markPostApprovalFetch = resolve;
    });

    proxy = await startSwarmBatchDelayProxy(server.url, `/api/projects/${id}/swarm/batches`, {
      isAfterHello: () => wsHelloSeen,
      onStaleFetchAfterHello: () => markStaleFetchAfterHello(),
      onPostApprovalFetch: () => markPostApprovalFetch(),
    });

    racingTab = await context.newPage();
    await racingTab.addInitScript(() => {
      const targetWindow = window as unknown as { __swarmDecisionButtonsSeen?: boolean };
      targetWindow.__swarmDecisionButtonsSeen = false;
      const check = () => {
        if (
          document.querySelector('[data-testid="swarm-batch-approve"]') ||
          document.querySelector('[data-testid="swarm-batch-reject"]')
        ) {
          targetWindow.__swarmDecisionButtonsSeen = true;
        }
      };
      const start = () => {
        check();
        new MutationObserver(check).observe(document.documentElement, {
          childList: true,
          subtree: true,
        });
      };
      if (document.documentElement) start();
      else document.addEventListener("DOMContentLoaded", start, { once: true });
    });

    const launch = new URL(server.launchUrl);
    await racingTab.goto(`${proxy.url}${launch.pathname}${launch.search}${launch.hash}`);

    racingTab.on("websocket", (ws) => {
      ws.on("framereceived", (frame) => {
        if (typeof frame.payload !== "string") return;
        try {
          const parsed = JSON.parse(frame.payload) as { type?: unknown };
          if (parsed.type === "hello") {
            wsHelloSeen = true;
            markWsHello();
          }
        } catch {}
      });
    });

    await racingTab.goto(`${proxy.url}/projects/${id}/pm`);
    await wsHelloReady;
    await staleFetchAfterHelloReady;

    proxy.stopHolding();
    const approveResponsePromise = page.waitForResponse((r) =>
      r.url().endsWith(`/batches/${batch.batchId}/approve`),
    );
    await approveTabA.click();
    const approveResponse = await approveResponsePromise;
    expect(approveResponse.ok(), `HTTP ${approveResponse.status()}`).toBeTruthy();

    await expect(page.getByTestId(`swarm-batch-${batch.batchId}`)).toHaveAttribute(
      "data-batch-state",
      "active",
    );
    await expect(page.getByTestId("swarm-batch-approve")).toHaveCount(0);
    await expect(page.getByTestId("swarm-batch-reject")).toHaveCount(0);

    await expect(settledTab.getByTestId(`swarm-batch-${batch.batchId}`)).toHaveAttribute(
      "data-batch-state",
      "active",
    );
    await expect(settledTab.getByTestId("swarm-batch-approve")).toHaveCount(0);
    await expect(settledTab.getByTestId("swarm-batch-reject")).toHaveCount(0);
    await expect(settledTab.getByTestId("swarm-slice-run-id-alpha")).toBeVisible();
    await expect(settledTab.getByTestId("swarm-slice-run-id-beta")).toBeVisible();

    await postApprovalFetchReady;
    proxy.releaseStaleFetches();

    await expect(racingTab.getByTestId(`swarm-batch-${batch.batchId}`)).toHaveAttribute(
      "data-batch-state",
      "active",
    );
    await expect(racingTab.getByTestId("swarm-slice-run-id-alpha")).toBeVisible();
    await expect(racingTab.getByTestId("swarm-slice-run-id-beta")).toBeVisible();
    await expect(racingTab.getByTestId("swarm-batch-approve")).toHaveCount(0);
    await expect(racingTab.getByTestId("swarm-batch-reject")).toHaveCount(0);

    const decisionButtonsEverShown = await racingTab.evaluate(
      () =>
        (window as unknown as { __swarmDecisionButtonsSeen?: boolean })
          .__swarmDecisionButtonsSeen === true,
    );
    expect(decisionButtonsEverShown).toBe(false);
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(2);
  } finally {
    await proxy?.close().catch(() => {});
    await racingTab?.close().catch(() => {});
    await settledTab?.close().catch(() => {});
    await server.stop();
  }
});

async function proposePlan(
  page: Page,
  server: Awaited<ReturnType<typeof startE2eServer>>,
  name: string,
) {
  const headers = { authorization: `Bearer ${server.token}` };
  await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
  const created = await page.request.post(`${server.url}/api/projects`, {
    headers,
    data: { name, path: server.repo },
  });
  expect(created.ok()).toBeTruthy();
  const { id } = (await created.json()).project;
  writeFileSync(
    join(server.afStateDir, "board.json"),
    JSON.stringify({
      schema: "af-board/1",
      projects: [
        {
          id,
          path: server.repo,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: { cards: [], runs: [], requests: [] },
        },
      ],
    }),
  );
  const role = await page.request.post(`${server.url}/api/orchestration/projects/${id}/pm`, {
    headers,
    data: { provider: "claude" },
  });
  expect(role.ok()).toBeTruthy();
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/projects/${id}/pm`);
  const composer = page.getByRole("combobox", { name: /^(Message|메시지)$/ });
  await composer.fill("Plan two independent changes");
  await composer.press("Enter");
  await expect(page.getByTestId("swarm-batch-edit")).toBeEnabled();
  const readPlan = async () => {
    const listed = await page.request.get(`${server.url}/api/projects/${id}/swarm/batches`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    const [batch] = (await listed.json()).batches;
    if (!batch) throw new Error("Expected proposed swarm batch");
    return batch;
  };
  return { id, readPlan };
}

test("owner edits the plan, the edit survives a restart, and only the edited plan starts", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true, env: planningProvider() });
  try {
    const { id, readPlan } = await proposePlan(page, server, "Swarm edit");
    const old = await readPlan();

    await page.getByTestId("swarm-batch-edit").click();
    const form = page.getByTestId("swarm-edit-form");
    await expect(page.getByTestId("swarm-batch-approve")).toHaveCount(0);
    await form.getByLabel(/^(할 일|Task)$/).fill("Rewrite the alpha report");
    await form.getByLabel(/^(맡은 폴더|Assigned folders)$/).fill("reports");
    await form.getByRole("button", { name: /^(제공자와 모델|Provider and model)/ }).click();
    const picker = page.getByTestId("model-picker");
    await picker.getByRole("option", { name: /^Discovered Claude/ }).click();
    await picker.getByRole("radio", { name: /Max/ }).click();
    await page.getByTestId("swarm-edit-slice-beta").getByRole("button").first().click();
    await form.getByLabel(/^(맡은 폴더|Assigned folders)$/).fill("reports/beta");
    await form.getByLabel(/^(끝나는 조건|Done when)$/).fill("npm run check");
    await page.getByTestId("swarm-edit-save").click();

    await expect(page.getByTestId("swarm-edit-problem")).toContainText(
      /폴더가 다른 작업과 겹치거나|overlap/,
    );
    await expect(form.getByLabel(/^(끝나는 조건|Done when)$/)).toHaveValue("npm run check");
    expect((await readPlan()).planSha).toBe(old.planSha);

    await form.getByLabel(/^(맡은 폴더|Assigned folders)$/).fill("beta");
    await page.getByTestId("swarm-edit-save").click();
    await expect(page.getByTestId("swarm-edit-saved")).toBeVisible();
    const edited = await readPlan();
    expect(edited.planSha).not.toBe(old.planSha);
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(0);

    const oldApproval = await page.request.post(
      `${server.url}/api/projects/${id}/swarm/batches/${old.batchId}/approve`,
      {
        headers: { authorization: `Bearer ${server.token}` },
        data: { planSha: old.planSha },
      },
    );
    expect(oldApproval.status()).toBe(409);
    expect((await oldApproval.json()).error.code).toBe("plan_sha_mismatch");
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(0);

    await server.restart();
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${id}/pm`);
    const alpha = page.getByTestId("swarm-slice-alpha");
    await expect(alpha).toContainText("Rewrite the alpha report");
    await expect(alpha).toContainText("claude / claude-fable-5-2 max");
    await expect(page.getByTestId("swarm-slice-beta")).toContainText("npm run check");

    const decision = page.waitForResponse((r) => r.url().endsWith("/approve"));
    await page.getByTestId("swarm-batch-approve").click();
    const response = await decision;
    expect(response.request().postDataJSON()).toEqual({ planSha: edited.planSha });
    expect(response.ok(), `HTTP ${response.status()}`).toBeTruthy();
    await expect.poll(() => readAfStartCalls(server.afStateDir).length).toBe(2);
    const starts = readAfStartCalls(server.afStateDir);
    const alphaStart = starts.find((line) => line.includes("Rewrite the alpha report"));
    expect(alphaStart).toContain("claude-fable-5-2");
    expect(alphaStart).toContain('"max"');
    expect(starts.join("\n")).not.toContain("Update alpha reporting");
  } finally {
    await server.stop();
  }
});

test("owner keeps a half-written edit when the PM changes the plan first", async ({ page }) => {
  const server = await startE2eServer({ useAfStub: true, env: planningProvider() });
  try {
    const { id, readPlan } = await proposePlan(page, server, "Swarm edit race");
    await page.getByTestId("swarm-batch-edit").click();
    const task = page.getByTestId("swarm-edit-form").getByLabel(/^(할 일|Task)$/);
    await task.fill("My unfinished words");

    const { batchId, planSha, slices } = await readPlan();
    const elsewhere = await page.request.patch(
      `${server.url}/api/projects/${id}/swarm/batches/${batchId}`,
      {
        headers: { authorization: `Bearer ${server.token}` },
        data: {
          planSha,
          slices: slices.map((slice: Record<string, unknown>) => ({
            ref: slice.ref,
            task: `Changed elsewhere ${slice.ref}`,
            ownedPaths: slice.ownedPaths,
            acceptanceCommand: slice.acceptanceCommand,
            provider: slice.provider,
            model: slice.model,
            effort: slice.effort,
          })),
        },
      },
    );
    expect(elsewhere.ok(), await elsewhere.text()).toBeTruthy();

    await expect(page.getByTestId("swarm-edit-problem")).toContainText(
      /그사이 계획이 바뀌어서|changed/,
    );
    await expect(page.getByTestId("swarm-edit-save")).toBeDisabled();
    await expect(task).toHaveValue("My unfinished words");
    await page.getByTestId("swarm-edit-cancel").click();
    await expect(page.getByTestId("swarm-slice-alpha")).toContainText("Changed elsewhere alpha");
  } finally {
    await server.stop();
  }
});

test("owner edits a plan with a workflow and the edited plan keeps it", async ({ page }) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: planningProvider(["alpha", "beta"], { alpha: "bugfix" }),
  });
  try {
    const { readPlan } = await proposePlan(page, server, "Swarm edit workflow");
    await page.getByTestId("swarm-batch-edit").click();
    await expect(page.getByTestId("swarm-slice-workflow-alpha")).toContainText("버그 수정");
    await page
      .getByTestId("swarm-edit-form")
      .getByLabel(/^(할 일|Task)$/)
      .fill("Fix the alpha total");
    await page.getByTestId("swarm-edit-save").click();
    await page.getByTestId("swarm-edit-view").click();
    await expect(page.getByTestId("swarm-slice-workflow-alpha")).toContainText("버그 수정");

    const { planSha } = await readPlan();
    const decision = page.waitForResponse((r) => r.url().endsWith("/approve"));
    await page.getByTestId("swarm-batch-approve").click();
    const response = await decision;
    expect(response.request().postDataJSON()).toEqual({ planSha, compositionsShown: true });
    expect(response.ok(), `HTTP ${response.status()}`).toBeTruthy();
    await expect.poll(() => readAfStartCalls(server.afStateDir).length).toBe(2);
    expect(
      readAfStartCalls(server.afStateDir).find((line) => line.includes("Fix the alpha total")),
    ).toMatch(/"--composition","bugfix"/);
  } finally {
    await server.stop();
  }
});
