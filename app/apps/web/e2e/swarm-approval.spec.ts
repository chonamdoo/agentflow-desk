import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import {
  createServer,
  request as httpRequest,
  type IncomingHttpHeaders,
  type Server,
} from "node:http";
import { type AddressInfo, connect as netConnect, type Socket } from "node:net";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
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

function seedCustomWorkflow(repo: string, relPath: string, description: string) {
  const workflowId =
    relPath
      .split("/")
      .at(-1)
      ?.replace(/\.yaml$/, "") ?? "demo-flow";
  const initialYaml = [
    `id: ${workflowId}`,
    "version: 1",
    "kind: graph",
    `description: ${description}`,
    "entry: spec",
    "nodes:",
    "  spec:       {kind: spec, phase: spec_pending}",
    "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}",
    "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}",
    "  verify:     {kind: verify, phase: verifying, scope: run}",
    "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}",
    "  spec_check: {kind: spec_check, phase: verifying}",
    "  done:       {kind: done, disposition: pr}",
    "routes:",
    "  spec:       {baselined: plan}",
    "  plan:       {validated: work}",
    "  work:       {exited: verify}",
    "  verify:     {green: review, fail: work, error: '@blocked'}",
    "  review:     {approve: spec_check, request-changes: work}",
    "  spec_check: {met: done, unmet: plan}",
    "",
  ].join("\n");
  const workflowPath = join(repo, relPath);
  mkdirSync(join(repo, ".agent-flow", "compositions"), { recursive: true });
  writeFileSync(workflowPath, initialYaml);
  execFileSync("git", ["-C", repo, "add", relPath]);
  execFileSync("git", [
    "-C",
    repo,
    "-c",
    "user.name=e2e",
    "-c",
    "user.email=e2e@example.test",
    "commit",
    "-q",
    "-m",
    `add ${workflowId}`,
  ]);
  mkdirSync(join(repo, ".git", "agent-flow", "kit"), { recursive: true });
  writeFileSync(
    join(repo, ".git", "agent-flow", "kit", "kit.json"),
    JSON.stringify({ kit: { version: "0.2.0", capabilities: ["run", "afdesk/5"] } }),
  );
  return { workflowPath, initialYaml };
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

test("owner sees restore-and-retry guidance when a planned workflow changes before approval", async ({
  page,
}) => {
  const workflowRelPath = ".agent-flow/compositions/demo-flow.yaml";
  const server = await startE2eServer({
    useAfStub: true,
    env: planningProvider(["alpha", "beta"], { alpha: workflowRelPath }),
  });
  try {
    const { workflowPath, initialYaml } = seedCustomWorkflow(
      server.repo,
      workflowRelPath,
      "initial workflow for swarm refusal e2e",
    );

    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { theme: "system", language: "ko" } },
    });
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Swarm workflow changed", path: server.repo },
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
            kit: {
              version: "0.2.0",
              capabilities: ["run", "afdesk/5"],
              differs_from_machine: false,
            },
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
    await composer.fill("Plan alpha with the custom workflow");
    await composer.press("Enter");

    const workflow = page.getByTestId("swarm-slice-workflow-alpha");
    await expect(workflow).toContainText(/demo-flow\.yaml · [0-9a-f]{12}/);
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(0);

    writeFileSync(
      workflowPath,
      initialYaml.replace("initial workflow for swarm refusal e2e", "changed after plan"),
    );

    const approve = page.getByTestId("swarm-batch-approve");
    const refusalPromise = page.waitForResponse(
      (r) => r.request().method() === "POST" && r.url().endsWith("/approve"),
    );
    await approve.click();
    const refusal = await refusalPromise;
    expect(refusal.status()).toBe(409);
    const refusalBody = (await refusal.json()) as { error?: { code?: string } | string };
    const refusalCode =
      typeof refusalBody.error === "string" ? refusalBody.error : refusalBody.error?.code;
    expect(refusalCode).toBe("composition_changed");
    await expect(
      page.getByText(
        /계획을 만든 뒤 작업 흐름이 바뀌었거나 지워져.*되돌리고 다시 승인|Restore the workflow file and approve again/,
      ),
    ).toBeVisible();
    if (process.env.AF_EVIDENCE_DIR) {
      const evidenceDir = process.env.AF_EVIDENCE_DIR;
      mkdirSync(evidenceDir, { recursive: true });
      for (const theme of ["light", "dark"] as const) {
        await page.emulateMedia({ colorScheme: theme });
        await expect(page.locator("html")).toHaveClass(theme === "dark" ? /dark/ : /^(?!.*dark)/);
        for (const width of [1440, 320]) {
          await page.setViewportSize({ width, height: 900 });
          await page.evaluate(() =>
            Promise.allSettled(document.getAnimations().map((a) => a.finished)),
          );
          await page.waitForTimeout(150);
          await page.screenshot({
            path: join(evidenceDir, `workflow-retry-${theme}-${width}.png`),
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 720 });
    }
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(0);

    writeFileSync(workflowPath, initialYaml);
    await expect(approve).toBeEnabled();
    const retryApprovePromise = page.waitForResponse(
      (r) => r.request().method() === "POST" && r.url().endsWith("/approve"),
    );
    await approve.click();
    const retryApprove = await retryApprovePromise;
    expect(retryApprove.ok(), `HTTP ${retryApprove.status()}`).toBeTruthy();
    await expect(approve).toHaveCount(0);
    await expect.poll(() => readAfStartCalls(server.afStateDir).length).toBe(2);
    const starts = readAfStartCalls(server.afStateDir);
    const startOf = (ref: string) =>
      starts.find((line) => line.includes(`Update ${ref} reporting`));
    expect(startOf("alpha")).toContain(workflowRelPath);
    expect(startOf("beta")).toBeDefined();
    expect(startOf("beta")).not.toContain("--composition");
  } finally {
    await server.stop();
  }
});

test("partial failure displays unknown status, requires explicit retry, and preserves existing run IDs", async ({
  page,
}) => {
  const workflowRelPath = ".agent-flow/compositions/retry-flow.yaml";
  const server = await startE2eServer({
    useAfStub: true,
    env: planningProvider(["alpha", "beta", "gamma"], { gamma: workflowRelPath }),
  });
  try {
    const { workflowPath, initialYaml } = seedCustomWorkflow(
      server.repo,
      workflowRelPath,
      "initial workflow for swarm retry e2e",
    );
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
            kit: {
              version: "0.2.0",
              capabilities: ["run", "afdesk/5"],
              differs_from_machine: false,
            },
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
    expect(approveResponse.request().postDataJSON()).toEqual({
      planSha: batch.planSha,
      compositionsShown: true,
    });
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

    writeFileSync(
      workflowPath,
      initialYaml.replace("initial workflow for swarm retry e2e", "changed before retry"),
    );
    const retryChangedPromise = page.waitForResponse((r) =>
      r.url().endsWith(`/batches/${batch.batchId}/retry`),
    );
    await page.getByTestId("swarm-batch-retry-failed").click();
    const retryChangedResponse = await retryChangedPromise;
    expect(retryChangedResponse.request().postDataJSON()).toEqual({
      planSha: batch.planSha,
      sliceRefs: ["gamma"],
    });
    expect(retryChangedResponse.status()).toBe(409);
    const retryChangedBody = (await retryChangedResponse.json()) as {
      error?: { code?: string } | string;
    };
    const retryChangedCode =
      typeof retryChangedBody.error === "string"
        ? retryChangedBody.error
        : retryChangedBody.error?.code;
    expect(retryChangedCode).toBe("composition_changed");
    await expect(
      page.getByText(
        /승인한 작업 흐름이 바뀌었거나 지워져.*되돌리고 다시 시도.*start_session.*둘 이상|workflow for this approved change was changed or removed.*start_session.*two or more changes/i,
      ),
    ).toBeVisible();
    expect(readAfStartCalls(server.afStateDir)).toHaveLength(2);

    writeFileSync(workflowPath, initialYaml);
    await expect(page.getByTestId("swarm-batch-retry-failed")).toBeEnabled();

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
