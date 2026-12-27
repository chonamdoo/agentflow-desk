import { mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createSocket } from "node:net";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Locator, type Page, type TestInfo, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import { type E2eServer, startE2eServer } from "./support/server";

const SERVER_LIMIT_KEYS = [
  "maxConcurrentBuilds",
  "maxOpenPrs",
  "dailyBudgetUsd",
  "itemBudgetUsd",
  "consecutiveFailureLimit",
  "maxReviewableLines",
  "maxReviewableFiles",
  "maxFixAttempts",
  "protectedPaths",
  "trustedAuthors",
  "intakeBatchLimit",
  "ciGraceSeconds",
  "mainCiWatchSeconds",
  "specApproval",
  "postMergeWatch",
];

function apiFor(server: E2eServer, page: Page) {
  return async (method: string, path: string, data?: unknown) => {
    const res = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
    return res.json();
  };
}

async function captureFit(
  page: Page,
  info: TestInfo,
  target: Locator,
  name: string,
  focus: Locator = target,
) {
  for (const width of [1280, 320]) {
    await page.setViewportSize({ width, height: 900 });
    for (const theme of ["dark", "light"] as const) {
      await page.emulateMedia({ colorScheme: theme });
      await expect
        .poll(() => page.locator("html").evaluate((el) => el.classList.contains("dark")))
        .toBe(theme === "dark");
      await focus.scrollIntoViewIfNeeded();
      const problems = await target.evaluate((root) => {
        const bounds = root.getBoundingClientRect();
        const found: string[] = [];
        if (bounds.left < -1 || bounds.right > window.innerWidth + 1) found.push("root outside");
        for (const el of root.querySelectorAll<HTMLElement>(
          "button, input, textarea, dt, dd, p, code, .badge",
        )) {
          const rect = el.getBoundingClientRect();
          if (rect.width === 0 || rect.height === 0) continue;
          if (rect.left < bounds.left - 1 || rect.right > bounds.right + 1) {
            found.push(`outside: ${el.textContent?.slice(0, 40)}`);
          }
          const text = el.tagName === "BUTTON" && el.textContent?.trim();
          if (text && el.scrollWidth > el.clientWidth + 1) found.push(`clipped: ${text}`);
        }
        return found;
      });
      expect(problems, `${name} ${width} ${theme}`).toEqual([]);
      await page.screenshot({ path: info.outputPath(`${name}-${width}-${theme}.png`) });
    }
  }
  await page.setViewportSize({ width: 1280, height: 900 });
}

test("factory limits save with only server keys and survive a reload (#2562, #3254)", async ({
  page,
}, info) => {
  const server = await startFactoryServer();
  try {
    const project = await openFactoryProject(server, page, true);
    const api = apiFor(server, page);
    await api("PUT", `/projects/${project.id}/vision`, { vision: "# Vision\n- Small changes\n" });
    const path = `${server.url}/projects/${project.id}`;
    await page.goto(path);
    await page.getByTestId("autonomy-mode-button").click();
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("button", { name: /^Software factory/ }).click();
    for (const name of ["Merge automatically", "Allow deploys", "Require CI"]) {
      await expect(dialog.getByRole("switch", { name })).toHaveCount(0);
    }
    const save = async (button: string) => {
      const saved = page.waitForResponse(
        (res) => res.request().method() === "PUT" && res.url().endsWith("/autonomy"),
      );
      await dialog.getByRole("button", { name: button }).click();
      const response = await saved;
      expect(response.status(), await response.text()).toBe(200);
      const sent = response.request().postDataJSON();
      expect(Object.keys(sent.limits).filter((key) => !SERVER_LIMIT_KEYS.includes(key))).toEqual(
        [],
      );
      return sent;
    };
    await dialog.getByLabel("Daily budget (USD)", { exact: true }).fill("5");
    await dialog.getByLabel("Revise rounds", { exact: true }).fill("1");
    await save("Switch to Software factory");

    await expect
      .poll(async () => (await api("GET", `/projects/${project.id}/factory`)).worker?.attached)
      .not.toBe(false);
    await page.reload();
    await page.getByTestId("autonomy-mode-button").click();
    const learn = dialog.getByRole("switch", { name: "Learn from reviews" });
    await expect(learn).toBeChecked();
    await expect(dialog.getByLabel("Revise rounds", { exact: true })).toHaveValue("1");
    await learn.click();
    const sent = await save("Save settings");
    expect(Object.keys(sent.tuning).filter((key) => key !== "spotCheckPercent")).toEqual([
      "learnFromReviews",
    ]);
    const status = await api("GET", `/projects/${project.id}/factory`);
    expect(status.loop.loop.limits).toMatchObject({ maxFixAttempts: 1, dailyBudgetUsd: 5 });
    expect(status.loop.loop.tuning.learnFromReviews).toBe(false);

    await page.reload();
    await page.getByTestId("autonomy-mode-button").click();
    await expect(dialog.getByLabel("Revise rounds", { exact: true })).toHaveValue("1");
    await expect(dialog.getByRole("switch", { name: "Learn from reviews" })).not.toBeChecked();
    const rounds = dialog.getByLabel("Revise rounds", { exact: true });
    await captureFit(page, info, dialog, "factory-settings", rounds);
    await captureFit(page, info, dialog, "factory-learn", learn);
  } finally {
    await server.stop();
  }
});

test("the owner adds a custom MCP server and manages its OAuth token (#3325, #3932)", async ({
  page,
}, info) => {
  const bearers: string[] = [];
  const received: string[] = [];
  const longId = `remote-notes-${"x".repeat(50)}`;
  const remote = createServer((req, res) => {
    let body = "";
    req.on("data", (chunk) => {
      body += chunk;
    });
    req.on("end", () => {
      res.setHeader("content-type", "application/json");
      if (req.url === "/token") {
        res.end(
          JSON.stringify({ access_token: "rotated-token", expires_in: 3600, token_type: "Bearer" }),
        );
        return;
      }
      bearers.push(String(req.headers.authorization ?? ""));
      received.push(`${JSON.stringify(req.headers)}${body}`);
      const message = JSON.parse(body || "{}");
      if (message.id === undefined) {
        res.statusCode = 202;
        res.end();
        return;
      }
      const result =
        message.method === "tools/list"
          ? { tools: [{ name: "search_notes", description: "Search notes" }] }
          : { protocolVersion: "2025-03-26", serverInfo: { name: "notes", version: "1.0.0" } };
      res.end(JSON.stringify({ jsonrpc: "2.0", id: message.id, result }));
    });
  });
  await new Promise<void>((resolve) => remote.listen(0, "127.0.0.1", resolve));
  const address = remote.address();
  if (!address || typeof address === "string") throw new Error("no port");
  const origin = `http://127.0.0.1:${address.port}`;
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = apiFor(server, page);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "en" } });
    const bins = join(server.home, "mcp-bins");
    mkdirSync(bins, { recursive: true });
    const script = join(bins, "local.mjs");
    writeFileSync(
      script,
      `import readline from "node:readline";
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.id === undefined) return;
  const result = msg.method === "tools/list"
    ? { tools: [{ name: "list_files" }] }
    : { protocolVersion: "2025-03-26", serverInfo: { name: "local", version: "1.0.0" } };
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result }) + "\\n");
});
`,
    );
    await page.goto(`${server.url}/agents?tab=mcp&project=global`);
    const view = page.getByTestId("mcp-marketplace-view");
    const dialog = page.getByRole("dialog");

    await view.getByRole("button", { name: "Add your own" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("My files");
    await dialog.getByLabel("Install ID").fill("my-files");
    await dialog.getByLabel("Command", { exact: true }).fill("node");
    await dialog.getByLabel("Arguments (one per line)").fill(script);
    const add = dialog.getByRole("button", { name: "Add", exact: true });
    await expect(add).toBeDisabled();
    await dialog.getByRole("checkbox", { name: /approve running/ }).check();
    await dialog.getByRole("button", { name: "Test connection" }).click();
    await expect(dialog.getByRole("status")).toContainText("1 tools");
    await captureFit(page, info, dialog, "mcp-custom");
    await add.click();
    const local = view.getByTestId("mcp-installed-row-my-files");
    await expect(local.getByTestId("mcp-install-usability-my-files")).not.toHaveText("", {
      timeout: 30_000,
    });
    await expect(local.getByRole("button", { name: /OAuth/ })).toHaveCount(0);
    await expect(view.getByTestId("mcp-marketplace-installs-error")).toHaveCount(0);
    await expect
      .poll(async () => (await api("GET", "/mcp-marketplace/installs")).installs[0]?.lastTestOk)
      .toBe(true);

    await view.getByRole("button", { name: "Add your own" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("Remote notes");
    await dialog.getByLabel("Install ID").fill("my-files");
    await expect(dialog.getByRole("alert")).toContainText("already used");
    await dialog.getByLabel("Install ID").fill(longId);
    await dialog.getByRole("button", { name: "Add secret" }).click();
    await dialog.getByLabel("Secret name 1").fill("LOCAL_KEY");
    await dialog.getByLabel("Secret value 1").fill("local-only-secret");
    await captureFit(page, info, dialog, "mcp-secret", dialog.getByLabel("Secret value 1"));
    await dialog.getByRole("button", { name: "Remote URL (HTTP)" }).click();
    await expect(dialog.getByLabel("Secret value 1")).toHaveCount(0);
    await dialog.getByLabel("Server URL", { exact: true }).fill(`${origin}/mcp`);
    await dialog.getByRole("checkbox", { name: /approve running/ }).check();
    const installed = page.waitForRequest((req) => req.url().endsWith("/mcp-marketplace/install"));
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    expect((await installed).postData()).not.toContain("local-only-secret");
    const row = view.getByTestId(`mcp-installed-row-${longId}`);
    await expect(row).toBeVisible();

    await row.getByRole("button", { name: "Add OAuth token" }).click();
    await dialog.getByLabel("Access token", { exact: true }).fill("first-token");
    await dialog.getByLabel("Refresh token (optional)").fill("refresh-secret");
    await dialog.getByLabel("Token URL (https, needed to refresh)").fill(`${origin}/token`);
    await dialog.getByLabel("Client ID (needed to refresh)").fill("notes-client");
    const save = dialog.getByRole("button", { name: "Save", exact: true });
    await expect(save).toBeDisabled();
    await dialog.getByLabel("Expires in (seconds, optional)").fill("-1");
    await dialog.getByRole("checkbox", { name: /approve storing/ }).check();
    await expect(save).toBeDisabled();
    await dialog.getByLabel("Expires in (seconds, optional)").fill("");
    await dialog.getByRole("checkbox", { name: /approve storing/ }).check();
    await captureFit(page, info, dialog, "mcp-oauth");
    await save.click();
    await expect(row.getByTestId(`mcp-oauth-status-${longId}`)).toHaveText("OAuth connected");

    await row.getByRole("button", { name: "Refresh token" }).click();
    await expect(view.getByTestId("mcp-marketplace-status")).toContainText("Refreshed the token");
    await row.getByTestId(`mcp-test-${longId}`).click();
    await expect.poll(() => bearers.at(-1)).toBe("Bearer rotated-token");
    const listed = JSON.stringify(await api("GET", "/mcp-marketplace/installs"));
    for (const secret of ["first-token", "rotated-token", "refresh-secret"]) {
      expect(listed).not.toContain(secret);
    }
    expect(received.join("\n")).not.toContain("local-only-secret");
    await captureFit(page, info, view.getByTestId("mcp-installed-section"), "mcp-installed");

    await row.getByTestId(`mcp-toggle-${longId}`).click();
    await expect(row.getByTestId(`mcp-toggle-${longId}`)).toHaveText("켜기");
    await row.getByTestId(`mcp-uninstall-${longId}`).click();
    await expect(row).toHaveCount(0);
  } finally {
    await server.stop();
    remote.close();
  }
});

async function freePort(): Promise<number> {
  const socket = createSocket();
  await new Promise<void>((resolve) => socket.listen(0, "127.0.0.1", resolve));
  const address = socket.address();
  if (!address || typeof address === "string") throw new Error("no port");
  await new Promise((resolve) => socket.close(resolve));
  return address.port;
}

test("a remote desktop session cannot add its own MCP server or OAuth token (#3932)", async ({
  page,
  browser,
}, info) => {
  const attachPort = await freePort();
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      const hostMode = join(base, "host-mode");
      writeFileSync(hostMode, "normal\n");
      return {
        ...env,
        AFDESK_HEADLESS_HOST: "1",
        AFDESK_HOST_MODE_FILE: hostMode,
        AFDESK_SSH_ATTACH_PORT: String(attachPort),
      };
    },
  });
  const context = await browser.newContext();
  try {
    const api = apiFor(server, page);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "en" } });
    const custom = {
      catalogId: "custom",
      installId: "remote-notes",
      name: "Remote notes",
      transport: "streamable-http",
      pinnedVersion: "custom",
      specWithoutSecrets: { type: "http", url: "https://notes.example.invalid/mcp" },
      confirmedByOwner: true,
      targetProviders: ["claude"],
    };
    await api("POST", "/mcp-marketplace/install", custom);
    const code = await api("POST", "/auth/device/issue", { label: "Second computer" });
    const attach = `http://127.0.0.1:${attachPort}`;
    const headers = { origin: attach };
    const exchanged = await context.request.post(`${attach}/api/auth/device/exchange`, {
      headers,
      data: { code: code.code, deviceLabel: "Second computer", instanceId: code.instanceId },
    });
    expect(exchanged.status(), await exchanged.text()).toBe(200);
    const remote = await context.newPage();
    await remote.goto(`${attach}/agents?tab=mcp&project=global`);
    const view = remote.getByTestId("mcp-marketplace-view");
    await expect(view.getByTestId("mcp-owner-blocked")).toContainText(
      "computer running the server",
    );
    await expect(view.getByRole("button", { name: "Add your own" })).toBeDisabled();
    await expect(view.getByRole("button", { name: "Add OAuth token" })).toBeDisabled();
    for (const [path, data] of [
      ["/mcp-marketplace/install", { ...custom, installId: "second" }],
      [
        "/mcp-marketplace/installs/remote-notes/oauth/token",
        { confirmedByOwner: true, oauth: { accessToken: "stolen" } },
      ],
    ] as const) {
      const refused = await context.request.post(`${attach}/api${path}`, { headers, data });
      expect(refused.status(), await refused.text()).toBe(403);
      expect((await refused.json()).error.code).toBe("local_confirmation_required");
    }
    await captureFit(remote, info, view.getByTestId("mcp-installed-section"), "mcp-remote-blocked");
  } finally {
    await context.close();
    await server.stop();
  }
});

test("a factory item shows its revise round, and an old saved limit still loads (#3254)", async ({
  page,
}, info) => {
  const server = await startFactoryServer();
  try {
    const project = await openFactoryProject(server, page, true);
    const api = apiFor(server, page);
    await api("PUT", `/projects/${project.id}/vision`, { vision: "# Vision\n- Small changes\n" });
    await api("PUT", `/projects/${project.id}/autonomy`, {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 5 },
    });
    const head = "a".repeat(40);
    const item = {
      id: "item-71",
      issue: {
        repo: "codeden-e2e/factory-demo",
        number: 71,
        title: "Fix the build",
        author: "owner",
        labels: [],
        created_at: 1_764_892_800,
      },
      work_type: "bug",
      trust: "trusted",
      fixAttempts: 2,
      last_request_id: "req-71",
      data: {
        stage: "held",
        reason: "needs_human",
        previous: {
          stage: "verifying",
          substage: "gates",
          run: "run-71",
          done_sha: head,
          pr: null,
          gates: null,
          ci_wait_since: null,
        },
      },
    };
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      db.prepare(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) VALUES (?, ?, 'held', 'issue:71', ?, ?, ?)",
      ).run(
        item.id,
        project.id,
        JSON.stringify(item),
        "2026-12-22T00:00:00Z",
        "2026-12-22T00:00:00Z",
      );
      db.prepare(
        "UPDATE projects SET factory_limits = json_set(factory_limits, '$.maxFixAttempts', 5) WHERE id = ?",
      ).run(project.id);
    } finally {
      db.close();
    }
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    const chip = page.getByTestId("pipeline-chip").filter({ hasText: "#71" });
    await expect(chip).toHaveAttribute("title", /Revise round 2 of 2/);
    await chip.scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("factory-revise-round.png") });
    await page.getByTestId("autonomy-mode-button").click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByLabel("Revise rounds", { exact: true })).toHaveValue("2");
    const saved = page.waitForResponse(
      (res) => res.request().method() === "PUT" && res.url().endsWith("/autonomy"),
    );
    await dialog.getByRole("button", { name: "Save settings" }).click();
    const response = await saved;
    expect(response.status(), await response.text()).toBe(200);
    expect(response.request().postDataJSON().limits.maxFixAttempts).toBe(2);
  } finally {
    await server.stop();
  }
});

test("a server without an update feed says so instead of failing (#3316)", async ({
  page,
}, info) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (_base, env) => ({ ...env, CODEDEN_UPDATE_CHECK: "1", AFDESK_UPDATE_CHECK_URL: "" }),
  });
  try {
    const api = apiFor(server, page);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    expect((await api("GET", "/updates")).checkConfigured).toBe(false);
    await page.goto(`${server.url}/settings/about`);
    const about = page.getByTestId("update-check");
    await expect(about).toHaveAttribute("data-phase", "not-configured");
    await expect(about.getByRole("button")).toHaveCount(0);
    await page.goto(`${server.url}/settings/updates`);
    const card = page.getByTestId("web-update-card");
    await expect(card).toHaveAttribute("data-phase", "not-configured");
    await expect(card.getByTestId("web-update-title")).toHaveText(
      "이 서버는 업데이트를 확인하지 않아요",
    );
    await expect(card.getByRole("button")).toHaveCount(0);
    await captureFit(page, info, card, "update-not-configured");
  } finally {
    await server.stop();
  }
});

test("project settings show where sessions run from the server's answer (#3926, #3941)", async ({
  page,
}, info) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = apiFor(server, page);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "en" } });
    const { project } = await api("POST", "/projects", { path: server.repo });
    const { backends } = await api("GET", "/execution/backends");
    const snapshot = await api("GET", "/snapshot");
    await page.goto(`${server.url}/projects/${project.id}?tab=settings`);
    const section = page
      .getByRole("region", { name: "Where it runs" })
      .or(page.locator("section", { has: page.getByRole("heading", { name: "Where it runs" }) }));
    await expect(section).toBeVisible();
    await expect(
      section
        .getByRole("button", { name: backends[0].label, exact: true })
        .or(section.getByRole("radio", { name: backends[0].label, exact: true })),
    ).toBeVisible();
    await expect(section.getByTestId("execution-host")).toContainText(snapshot.capabilities.os);
    await captureFit(page, info, section, "execution");
  } finally {
    await server.stop();
  }
});
