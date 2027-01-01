import { createHash } from "node:crypto";
import { once } from "node:events";
import { mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { makeTempRepo, startE2eServer } from "./support/server";

function writeExecutableScript(path: string, body: string): string {
  writeFileSync(path, body, { mode: 0o755 });
  return path;
}

test("C29-1: real server MCP marketplace lifecycle enforces installId, 4-axis usability, tool search, delete, and reconnect", async ({
  page,
}) => {
  const server = await startE2eServer();
  const scriptDir = join(server.home, "mcp-bins");
  mkdirSync(scriptDir, { recursive: true });
  const healthyScript = writeExecutableScript(
    join(scriptDir, "healthy.mjs"),
    `import readline from "node:readline";
const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.method === "initialize") {
    process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: "2025-03-26", serverInfo: { name: "c29-healthy", version: "1.0.0" } } }) + "\\n");
  } else if (msg.method === "tools/list") {
    process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { tools: [{ name: "search_tickets", description: "Search project tickets" }, { name: "list_docs" }] } }) + "\\n");
    process.exit(0);
  }
});
`,
  );
  const zeroToolsScript = writeExecutableScript(
    join(scriptDir, "zero.mjs"),
    `import readline from "node:readline";
const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.method === "initialize") {
    process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: "2025-03-26", serverInfo: { name: "c29-zero-tools", version: "1.0.0" } } }) + "\\n");
  } else if (msg.method === "tools/list") {
    process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { tools: [] } }) + "\\n");
    process.exit(0);
  }
});
`,
  );
  const brokenScript = writeExecutableScript(
    join(scriptDir, "broken.mjs"),
    `process.stderr.write("broken-mcp-startup\\n");
process.exit(1);
`,
  );

  const catalogPayload = JSON.stringify({
    schemaVersion: 1,
    entries: [
      {
        id: "c29-healthy",
        name: "c29-healthy",
        titleKo: "C29 정상 MCP",
        summaryKo: "도구 2개를 반환하는 정상 로컬 MCP",
        publisher: "AgentFlow Test",
        trustTier: "verified_official",
        category: "docs_knowledge",
        transport: "stdio",
        hostCompat: "both",
        riskTier: "read_only",
        defaultActionClasses: ["read_local"],
        pinnedPackage: { registry: "npm", name: "c29-healthy", exactVersion: "1.0.0" },
        commandTemplate: { command: "node", args: [healthyScript] },
        requiredSecrets: [],
        configFields: [],
        expectedToolsPreview: ["search_tickets", "list_docs"],
        tags: ["c29", "healthy"],
      },
      {
        id: "c29-zero-tools",
        name: "c29-zero-tools",
        titleKo: "C29 도구0개 MCP",
        summaryKo: "연결만 되고 도구가 없는 로컬 MCP",
        publisher: "AgentFlow Test",
        trustTier: "verified_official",
        category: "docs_knowledge",
        transport: "stdio",
        hostCompat: "both",
        riskTier: "read_only",
        defaultActionClasses: ["read_local"],
        pinnedPackage: { registry: "npm", name: "c29-zero-tools", exactVersion: "1.0.0" },
        commandTemplate: { command: "node", args: [zeroToolsScript] },
        requiredSecrets: [],
        configFields: [],
        expectedToolsPreview: [],
        tags: ["c29", "zero"],
      },
      {
        id: "c29-broken",
        name: "c29-broken",
        titleKo: "C29 연결실패 MCP",
        summaryKo: "시작 시 실패하는 로컬 MCP",
        publisher: "AgentFlow Test",
        trustTier: "community_pinned",
        category: "dev_code",
        transport: "stdio",
        hostCompat: "both",
        riskTier: "mutating_requires_approval",
        defaultActionClasses: ["write_scoped"],
        pinnedPackage: { registry: "npm", name: "c29-broken", exactVersion: "1.0.0" },
        commandTemplate: { command: "node", args: [brokenScript] },
        requiredSecrets: [],
        configFields: [],
        expectedToolsPreview: ["mutate_item"],
        tags: ["c29", "broken"],
      },
    ],
  });

  const remoteServer = createServer((_req, res) => {
    res.writeHead(200, {
      "Content-Type": "application/json",
      "Content-Length": Buffer.byteLength(catalogPayload),
    });
    res.end(catalogPayload);
  });

  try {
    remoteServer.listen(0, "127.0.0.1");
    await once(remoteServer, "listening");
    const addr = remoteServer.address();
    expect(addr && typeof addr !== "string").toBe(true);
    if (!addr || typeof addr === "string") return;

    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("POST", "/mcp-marketplace/refresh-remote", {
      url: `http://127.0.0.1:${addr.port}/catalog`,
      expectedSha256: createHash("sha256").update(catalogPayload).digest("hex"),
    });

    await page.goto(`${server.url}/agents?tab=mcp&project=${project.id}`);
    await expect(page.getByTestId("mcp-marketplace-view")).toBeVisible();
    await expect(page.getByTestId("mcp-marketplace-scope-badge")).toContainText(project.id);
    await expect(page.getByTestId("mcp-card-c29-broken")).toBeVisible();

    await page.getByTestId("mcp-install-open-c29-broken").click();
    await expect(page.getByTestId("mcp-drawer-install-id")).toHaveText("c29-broken");
    await page.getByTestId("mcp-install-preview-btn").click();
    await expect(page.getByTestId("mcp-preview-install-id")).toHaveText("c29-broken");
    await page.getByTestId("mcp-owner-confirm-checkbox").click();
    await page.getByTestId("mcp-preview-test-btn").click();
    await expect(page.getByTestId("mcp-preview-test-blocked")).toBeVisible();
    await expect(page.getByTestId("mcp-install-confirm-btn")).toBeDisabled();
    await page.getByTestId("mcp-install-back-btn").click();
    await page.getByTestId("mcp-install-cancel-btn").click();
    await expect(page.getByTestId("mcp-install-drawer")).toHaveCount(0);
    expect((await api("GET", "/mcp-marketplace/installs")).installs).toHaveLength(0);

    await page.getByTestId("mcp-install-open-c29-zero-tools").click();
    await page.getByTestId("mcp-install-preview-btn").click();
    await page.getByTestId("mcp-owner-confirm-checkbox").click();
    await page.getByTestId("mcp-install-confirm-btn").click();
    await expect(page.getByTestId("mcp-install-usability-c29-zero-tools")).toHaveText("사용 불가");
    await page.getByTestId("mcp-test-c29-zero-tools").click();
    await expect(page.getByTestId("mcp-install-connection-c29-zero-tools")).toHaveText(
      "연결됨 · 도구 0개",
    );
    await expect(page.getByTestId("mcp-install-usability-c29-zero-tools")).toHaveText("사용 불가");
    await expect(page.getByTestId("mcp-tool-search-count")).toHaveText("0개 도구");

    await page.getByTestId("mcp-install-open-c29-healthy").click();
    await page.getByTestId("mcp-provider-toggle-codex").click();
    await page.getByTestId("mcp-provider-toggle-agy").click();
    await page.getByTestId("mcp-install-preview-btn").click();
    await expect(page.getByTestId("mcp-preview-install-id")).toHaveText("c29-healthy");
    await page.getByTestId("mcp-owner-confirm-checkbox").click();
    await page.getByTestId("mcp-install-confirm-btn").click();

    await expect(page.getByTestId("mcp-install-id-c29-healthy")).toHaveText("c29-healthy");
    await expect(page.getByTestId("mcp-install-providers-c29-healthy")).toContainText(
      "Claude · Codex · Antigravity",
    );
    await expect(page.getByTestId("mcp-install-usability-c29-healthy")).toHaveText("사용 불가");
    await expect(page.getByTestId("mcp-tool-search-count")).toHaveText("0개 도구");

    await page.getByTestId("mcp-test-c29-healthy").click();
    await expect(page.getByTestId("mcp-install-usability-c29-healthy")).toHaveText("사용 가능");
    await expect(page.getByTestId("mcp-tool-search-count")).toHaveText("2개 도구");
    await page.getByTestId("mcp-tool-search-input").fill("search_tickets");
    await expect(page.getByTestId("mcp-tool-item-c29-healthy-search_tickets")).toBeVisible();
    await expect(page.getByTestId("mcp-tool-item-c29-healthy-list_docs")).toHaveCount(0);
    await page.getByTestId("mcp-tool-search-input").fill("");

    await page.getByTestId("mcp-toggle-c29-healthy").click();
    await expect(page.getByTestId("mcp-install-usability-c29-healthy")).toHaveText("사용 불가");
    await expect(page.getByTestId("mcp-install-permission-c29-healthy")).toHaveText(
      "권한 철회·비활성",
    );
    await expect(page.getByTestId("mcp-tool-search-count")).toHaveText("0개 도구");

    await page.getByTestId("mcp-configure-c29-healthy").click();
    await expect(page.getByTestId("mcp-existing-install-notice")).toContainText("c29-healthy");
    await page.getByTestId("mcp-install-cancel-btn").click();

    await page.getByTestId("mcp-uninstall-c29-healthy").click();
    await expect(page.getByTestId("mcp-installed-row-c29-healthy")).toHaveCount(0);
    await expect(page.getByTestId("mcp-marketplace-error")).toHaveCount(0);
    const afterDelete = await api("GET", "/mcp-marketplace/installs");
    expect(
      afterDelete.installs.some((i: { installId: string }) => i.installId === "c29-healthy"),
    ).toBe(false);

    await expect(page.getByTestId("mcp-install-open-c29-healthy")).toHaveText("미리보기 · 설치");
    await page.getByTestId("mcp-install-open-c29-healthy").click();
    await page.getByTestId("mcp-install-preview-btn").click();
    await expect(page.getByTestId("mcp-owner-confirm-checkbox")).not.toBeChecked();
    await page.getByTestId("mcp-owner-confirm-checkbox").click();
    await page.getByTestId("mcp-install-confirm-btn").click();

    await expect(page.getByTestId("mcp-install-usability-c29-healthy")).toHaveText("사용 불가");
    await page.getByTestId("mcp-test-c29-healthy").click();
    await expect(page.getByTestId("mcp-install-usability-c29-healthy")).toHaveText("사용 가능");
    await expect(page.getByTestId("mcp-tool-item-c29-healthy-search_tickets")).toBeVisible();
  } finally {
    remoteServer.closeAllConnections();
    await new Promise<void>((resolve) => remoteServer.close(() => resolve()));
    await server.stop();
  }
});

test("C29-2: real server manual MCP tab isolates 3 providers, user vs project scopes, duplicates, and single-entry delete", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
      return response.json();
    };

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});

    const dirB = join(server.home, "beta-parent");
    mkdirSync(dirB, { recursive: true });
    const repoB = makeTempRepo(dirB);
    const { project: projA } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { project: projB } = await api("POST", "/projects", {
      source: { type: "local", path: repoB },
    });
    await api("PATCH", `/projects/${projA.id}`, { name: "Alpha Project" });
    await api("PATCH", `/projects/${projB.id}`, { name: "Beta Project" });

    await page.goto(`${server.url}/agents?tab=mcp&project=${projA.id}`);
    await page.getByTestId("agents-mcp-subtab-manual").click();
    await expect(page.getByTestId("mcp-servers")).toBeVisible();
    await expect(page.getByText("No MCP servers configured")).toBeVisible();

    await page.getByRole("button", { name: /Add server/ }).click();
    let dialog = page.getByTestId("mcp-server-dialog");
    await dialog.getByRole("button", { name: "Antigravity" }).click();
    await dialog.getByRole("button", { name: "HTTP" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("agy-global");
    await dialog.getByLabel("URL").fill("https://mcp.example.com/agy");
    await dialog.getByRole("button", { name: "Review & save" }).click();
    await page.getByRole("button", { name: "Save to file" }).click();
    await expect(page.locator('[data-mcp="agy-global"][data-mcp-provider="agy"]')).toBeVisible();

    await page.getByRole("button", { name: /Add server/ }).click();
    dialog = page.getByTestId("mcp-server-dialog");
    await dialog.getByRole("button", { name: "Codex" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("codex-global");
    await dialog.getByLabel("Command").fill("node");
    await dialog.getByRole("button", { name: "Review & save" }).click();
    await page.getByRole("button", { name: "Save to file" }).click();
    await expect(
      page.locator('[data-mcp="codex-global"][data-mcp-provider="codex"]'),
    ).toBeVisible();

    await page.getByRole("button", { name: /Add server/ }).click();
    dialog = page.getByTestId("mcp-server-dialog");
    await dialog.getByRole("button", { name: "Project (.mcp.json)" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("proj-alpha-only");
    await dialog.getByLabel("Command").fill("node");
    await dialog.getByRole("button", { name: "Review & save" }).click();
    await page.getByRole("button", { name: "Save to file" }).click();
    await expect(
      page.locator('[data-mcp="proj-alpha-only"][data-mcp-scope="project"]'),
    ).toBeVisible();

    await page.getByRole("button", { name: /Add server/ }).click();
    dialog = page.getByTestId("mcp-server-dialog");
    await dialog.getByRole("button", { name: "Antigravity" }).click();
    await dialog.getByRole("button", { name: "HTTP" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("agy-global");
    await dialog.getByLabel("URL").fill("https://mcp.example.com/agy");
    await expect(dialog.getByTestId("mcp-duplicate-server-warning")).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Review & save" })).toBeDisabled();
    await dialog.getByRole("button", { name: /^(Cancel|취소)$/ }).click();

    await page.getByRole("button", { name: "Test agy-global" }).click();
    await expect(page.getByTestId("mcp-test-result")).toContainText(
      "Config syntax valid (not connected)",
    );

    await page.getByRole("combobox").click();
    await page.getByRole("option", { name: "Beta Project" }).click();
    await expect(page.locator('[data-mcp="proj-alpha-only"]')).toHaveCount(0);
    await expect(page.locator('[data-mcp="agy-global"]')).toBeVisible();
    await expect(page.locator('[data-mcp="codex-global"]')).toBeVisible();

    await page.getByRole("combobox").click();
    await page.getByRole("option", { name: "Alpha Project" }).click();
    await expect(page.locator('[data-mcp="proj-alpha-only"]')).toBeVisible();

    await page.getByRole("button", { name: "Remove proj-alpha-only" }).click();
    await page.getByRole("button", { name: "Remove server" }).click();
    await expect(page.locator('[data-mcp="proj-alpha-only"]')).toHaveCount(0);
    await expect(page.locator('[data-mcp="agy-global"]')).toBeVisible();
    await expect(page.locator('[data-mcp="codex-global"]')).toBeVisible();

    await page.getByRole("button", { name: /Add server/ }).click();
    dialog = page.getByTestId("mcp-server-dialog");
    await dialog.getByRole("button", { name: "Claude" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("agy-global");
    await dialog.getByLabel("Command").fill("node");
    await dialog.getByRole("button", { name: "Review & save" }).click();
    await page.getByRole("button", { name: "Save to file" }).click();
    await expect(page.locator('[data-mcp="agy-global"][data-mcp-provider="claude"]')).toBeVisible();
    await expect(page.locator('[data-mcp="agy-global"][data-mcp-provider="agy"]')).toBeVisible();

    const claudeTestRes = await api("POST", "/agent-config/mcp/test", {
      provider: "claude",
      scope: "user",
      name: "agy-global",
    });
    const agyTestRes = await api("POST", "/agent-config/mcp/test", {
      provider: "agy",
      scope: "user",
      name: "agy-global",
    });
    expect(claudeTestRes.transport).toBe("stdio");
    expect(agyTestRes.transport).toBe("http");

    const readonlyPair = await api("POST", "/network/mobile-pair", {
      allowLoopback: true,
      scope: "mobile:readonly",
    });
    const readonlyBaseUrl: string = readonlyPair.recommendedBaseUrl ?? server.url;
    const readonlyTokenResp = await fetch(`${readonlyBaseUrl}/api/auth/pair/exchange`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        code: readonlyPair.code,
        env: readonlyPair.environmentId,
        deviceId: "dev-c29-ro",
        deviceName: "c29-readonly-device",
        platform: "ios",
      }),
    });
    expect(readonlyTokenResp.ok).toBe(true);
    const readonlyTokenRes = (await readonlyTokenResp.json()) as {
      sessionToken?: string;
      accessToken?: string;
      token?: string;
    };
    const readonlyToken =
      readonlyTokenRes.sessionToken ?? readonlyTokenRes.accessToken ?? readonlyTokenRes.token;
    expect(typeof readonlyToken).toBe("string");
    const readonlyRes = await fetch(`${readonlyBaseUrl}/api/mcp-marketplace/install`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${readonlyToken}`,
      },
      body: JSON.stringify({
        intentId: "expired-intent",
        expectedIntentHash: "a".repeat(64),
        confirmedByOwner: true,
      }),
    });
    expect(readonlyRes.status).toBe(403);
    const readonlyManualRes = await fetch(`${readonlyBaseUrl}/api/agent-config/mcp`, {
      method: "PUT",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${readonlyToken}`,
      },
      body: JSON.stringify({
        provider: "claude",
        scope: "user",
        name: "ro-blocked",
        spec: { type: "stdio", command: "node" },
      }),
    });
    expect(readonlyManualRes.status).toBe(403);
    expect((await api("GET", "/mcp-marketplace/installs")).installs).toHaveLength(0);

    const previewRes = await api("POST", "/mcp-marketplace/preview", {
      catalogId: "github",
      targetProviders: ["claude"],
    });
    const replayFirst = await page.request.fetch(`${server.url}/api/mcp-marketplace/install`, {
      method: "POST",
      data: {
        intentId: previewRes.intentId,
        expectedIntentHash: "0".repeat(64),
        confirmedByOwner: true,
      },
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(replayFirst.status()).toBe(409);
    expect((await api("GET", "/mcp-marketplace/installs")).installs).toHaveLength(0);

    const [delRes, putRes] = await Promise.all([
      page.request.fetch(
        `${server.url}/api/agent-config/mcp?provider=codex&scope=user&name=codex-global`,
        {
          method: "DELETE",
          headers: { authorization: `Bearer ${server.token}` },
        },
      ),
      page.request.fetch(`${server.url}/api/agent-config/mcp`, {
        method: "PUT",
        data: {
          provider: "codex",
          scope: "user",
          name: "tab2-concurrent",
          spec: { type: "stdio", command: "node", args: ["tab2.js"] },
        },
        headers: { authorization: `Bearer ${server.token}` },
      }),
    ]);
    expect(delRes.ok()).toBe(true);
    expect(putRes.ok()).toBe(true);
    const afterConcurrent = await api("GET", `/agent-config/mcp?projectId=${projA.id}`);
    const afterNames = afterConcurrent.servers.map(
      (s: { provider: string; name: string }) => `${s.provider}:${s.name}`,
    );
    expect(afterNames).toContain("codex:tab2-concurrent");
    expect(afterNames).not.toContain("codex:codex-global");
  } finally {
    await server.stop();
  }
});

test("an SSE server connects on a real server and the page names the agents it will not reach", async ({
  page,
}) => {
  const upstream = createServer((req, res) => {
    if (req.headers.authorization !== "Bearer e2e-sse-token") {
      res.writeHead(401).end();
    } else if (req.method === "GET") {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write("event: endpoint\ndata: /messages\n\n");
      upstream.removeAllListeners("rpc").on("rpc", (reply: object) => {
        res.write(`event: message\ndata: ${JSON.stringify(reply)}\n\n`);
      });
    } else {
      let body = "";
      req.on("data", (chunk) => {
        body += chunk;
      });
      req.on("end", () => {
        const { id, method } = JSON.parse(body);
        res.writeHead(202).end();
        const result =
          method === "initialize"
            ? { protocolVersion: "2024-11-05", capabilities: {}, serverInfo: { name: "e2e" } }
            : { tools: [{ name: "search_notes" }, { name: "add_note" }] };
        if (id !== undefined) upstream.emit("rpc", { jsonrpc: "2.0", id, result });
      });
    }
  });
  upstream.listen(0, "127.0.0.1");
  await once(upstream, "listening");
  const address = upstream.address();
  if (!address || typeof address === "string") throw new Error("no port");
  const server = await startE2eServer();
  const notice = /SSE.*Grok Build|Grok Build.*SSE/;
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/agents?tab=mcp&project=global`);
    await page.getByRole("button", { name: /^(Add your own|직접 추가)$/ }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel(/^(Name|이름)$/).fill("Team notes");
    await dialog.getByLabel(/^(Install ID|설치 ID)$/).fill("team-notes");
    await dialog.getByRole("button", { name: "Grok Build" }).click();
    await expect(dialog.getByRole("status").filter({ hasText: notice })).toHaveCount(0);
    await dialog.getByRole("button", { name: /\(SSE\)/ }).click();
    await expect(dialog.getByRole("status").filter({ hasText: notice })).toHaveCount(0);
    await dialog.getByLabel(/^(Server URL|서버 URL)$/).fill(`http://127.0.0.1:${address.port}/sse`);
    await dialog.getByRole("button", { name: /^(Add secret|비밀 값 추가)$/ }).click();
    await dialog.getByLabel(/^(Secret name|비밀 이름) 1$/).fill("Authorization");
    await dialog.getByLabel(/^(Secret value|비밀 값) 1$/).fill("e2e-sse-token");
    await dialog.getByRole("checkbox", { name: /approve|승인/ }).check();
    await dialog.getByRole("button", { name: /^(Test connection|연결 시험)$/ }).click();
    await expect(dialog.getByText(/^(Connected|연결 확인됨).*2/)).toBeVisible();
    await dialog.getByRole("button", { name: /^(Add|추가)$/ }).click();
    await page.getByTestId("mcp-test-team-notes").click();
    const row = page.getByTestId("mcp-installed-row-team-notes");
    await expect(row.getByTestId("mcp-install-connection-team-notes")).toContainText("2");
    await expect(row.getByRole("status").filter({ hasText: notice })).toHaveCount(0);
  } finally {
    await server.stop();
    upstream.closeAllConnections();
    upstream.close();
  }
});

test("SSE MCP warns on Codex and agy when AFDESK_B_OFF=1 disables the server relay", async ({
  page,
}) => {
  const upstream = createServer((req, res) => {
    if (req.headers.authorization !== "Bearer e2e-sse-token") {
      res.writeHead(401).end();
    } else if (req.method === "GET") {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write("event: endpoint\ndata: /messages\n\n");
      upstream.removeAllListeners("rpc").on("rpc", (reply: object) => {
        res.write(`event: message\ndata: ${JSON.stringify(reply)}\n\n`);
      });
    } else {
      let body = "";
      req.on("data", (chunk) => {
        body += chunk;
      });
      req.on("end", () => {
        const { id, method } = JSON.parse(body);
        res.writeHead(202).end();
        const result =
          method === "initialize"
            ? { protocolVersion: "2024-11-05", capabilities: {}, serverInfo: { name: "e2e" } }
            : { tools: [{ name: "search_notes" }, { name: "add_note" }] };
        if (id !== undefined) upstream.emit("rpc", { jsonrpc: "2.0", id, result });
      });
    }
  });
  upstream.listen(0, "127.0.0.1");
  await once(upstream, "listening");
  const address = upstream.address();
  if (!address || typeof address === "string") throw new Error("no port");
  const server = await startE2eServer({
    env: (_base, env) => ({ ...env, AFDESK_B_OFF: "1" }),
  });
  const notice = /SSE.*Codex|Codex.*SSE/;
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/agents?tab=mcp&project=global`);
    await page.getByRole("button", { name: /^(Add your own|직접 추가)$/ }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel(/^(Name|이름)$/).fill("Relay off notes");
    await dialog.getByLabel(/^(Install ID|설치 ID)$/).fill("relay-off-notes");
    await dialog.getByRole("button", { name: "Codex" }).click();
    await expect(dialog.getByRole("status").filter({ hasText: notice })).toHaveCount(0);
    await dialog.getByRole("button", { name: /\(SSE\)/ }).click();
    await expect(dialog.getByRole("status").filter({ hasText: notice })).toBeVisible();
    await dialog.getByLabel(/^(Server URL|서버 URL)$/).fill(`http://127.0.0.1:${address.port}/sse`);
    await dialog.getByRole("button", { name: /^(Add secret|비밀 값 추가)$/ }).click();
    await dialog.getByLabel(/^(Secret name|비밀 이름) 1$/).fill("Authorization");
    await dialog.getByLabel(/^(Secret value|비밀 값) 1$/).fill("e2e-sse-token");
    await dialog.getByRole("checkbox", { name: /approve|승인/ }).check();
    await dialog.getByRole("button", { name: /^(Test connection|연결 시험)$/ }).click();
    await expect(dialog.getByText(/^(Connected|연결 확인됨).*2/)).toBeVisible();
    await dialog.getByRole("button", { name: /^(Add|추가)$/ }).click();
    await page.getByTestId("mcp-test-relay-off-notes").click();
    const row = page.getByTestId("mcp-installed-row-relay-off-notes");
    await expect(row.getByTestId("mcp-install-connection-relay-off-notes")).toContainText("2");
    await expect(row.getByRole("status").filter({ hasText: notice })).toBeVisible();
  } finally {
    await server.stop();
    upstream.closeAllConnections();
    upstream.close();
  }
});
