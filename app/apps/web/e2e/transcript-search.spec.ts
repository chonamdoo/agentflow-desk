import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test as base, expect, type Page } from "@playwright/test";
import { startLoopbackProxy } from "./support/loopback-proxy";
import { type E2eServer, startE2eServer } from "./support/server";

const first = "<b>Needle986</b> oldest";

function writeSearchProviderBin(base: string): string {
  const scriptPath = join(base, "search-fake-provider.mjs");
  const claudeNestedLines = [
    {
      type: "assistant",
      message: {
        content: [
          {
            type: "tool_use",
            id: "claude-parent-986",
            name: "Agent",
            input: { description: "Outer review", subagent_type: "reviewer" },
          },
        ],
      },
    },
    {
      type: "system",
      subtype: "task_started",
      task_id: "task-parent-986",
      tool_use_id: "claude-parent-986",
      task_type: "local_agent",
      description: "Outer review",
    },
    {
      type: "assistant",
      parent_tool_use_id: "claude-parent-986",
      message: {
        content: [
          {
            type: "tool_use",
            id: "claude-nested-986",
            name: "Agent",
            input: { description: first, subagent_type: "verifier" },
          },
        ],
      },
    },
    {
      type: "user",
      parent_tool_use_id: "claude-parent-986",
      message: {
        content: [
          {
            type: "tool_result",
            tool_use_id: "claude-nested-986",
            is_error: false,
            content: "Nested check complete",
          },
        ],
      },
      tool_use_result: { status: "completed" },
    },
    {
      type: "user",
      message: {
        content: [
          {
            type: "tool_result",
            tool_use_id: "claude-parent-986",
            is_error: false,
            content: "Outer review complete",
          },
        ],
      },
      tool_use_result: { status: "completed" },
    },
    {
      type: "result",
      subtype: "success",
      is_error: false,
      session_id: "e2e-search-session",
      result: "root done",
    },
  ];
  const scriptSource = [
    "const args = process.argv.slice(2);",
    'const joined = args.join(" ");',
    'if (args.includes("exec")) {',
    '  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-search-thread" }) + "\\n");',
    '  process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text: "ok" } }) + "\\n");',
    '  process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");',
    '} else if (joined.includes("root986 parent prompt")) {',
    `  for (const line of ${JSON.stringify(claudeNestedLines)}) {`,
    '    process.stdout.write(JSON.stringify(line) + "\\n");',
    "  }",
    "} else {",
    '  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", is_error: false, session_id: "e2e-search-session", result: "ok" }) + "\\n");',
    "}",
  ].join("\n");
  writeFileSync(scriptPath, `${scriptSource}\n`, "utf8");
  if (process.platform === "win32") {
    const cmdPath = join(base, "search-fake-provider.cmd");
    writeFileSync(cmdPath, `@echo off\r\n"${process.execPath}" "${scriptPath}" %*\r\n`, "utf8");
    return cmdPath;
  }
  const wrapperPath = join(base, "search-fake-provider");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

const test = base.extend<{ desk: Awaited<ReturnType<typeof setup>> }>({
  desk: async ({ page }, use) => {
    const server = await startE2eServer({
      env: (baseDir, env) => ({
        ...env,
        AFDESK_TEST_PROVIDER_BIN: writeSearchProviderBin(baseDir),
      }),
    });
    try {
      await use(await setup(page, server));
    } finally {
      await server.stop();
    }
  },
});

async function setup(page: Page, server: E2eServer) {
  const api = async (method: string, path: string, data?: unknown) => {
    const response = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
    return response.json();
  };
  await api("POST", "/setup/complete", {});
  const { project } = await api("POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const create = async (
    projectId: string,
    role: string,
    purpose: string,
    provider: "codex" | "claude" = "codex",
  ) => {
    const { sessionId } = await api("POST", "/sessions", {
      projectId,
      provider,
      role,
      purpose,
    });
    return sessionId as string;
  };
  const sessionId = await create(project.id, "agent", "before rename");
  const message = async (text: string, id = sessionId) => {
    const path = `/sessions/${id}`;
    await api("POST", `${path}/messages`, { text });
    await expect
      .poll(async () => (await api("GET", path)).turns.at(-1)?.status, {
        intervals: [20, 50, 100],
      })
      .toBe("completed");
  };
  const results = page.getByTestId("search-results-list");
  return {
    server,
    api,
    project,
    sessionId,
    create,
    message,
    results,
    rows: results.getByRole("link"),
  };
}

async function delayResponses(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: 800,
    downloadThroughput: -1,
    uploadThroughput: -1,
  });
  return cdp;
}

async function setPageHidden(page: Page, hidden: boolean) {
  await page.evaluate((nextHidden) => {
    Object.defineProperty(document, "hidden", { configurable: true, get: () => nextHidden });
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      get: () => (nextHidden ? "hidden" : "visible"),
    });
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
  }, hidden);
}

test("keeps all 51 rows on focus and opens the second-page child item outside the 20-turn window", async ({
  page,
  desk,
}) => {
  const { api, create, project, message, rows, results, server } = desk;
  const childSessionId = await create(project.id, "agent", "nested child search", "claude");
  const path = `/sessions/${childSessionId}`;
  await message("root986 parent prompt", childSessionId);
  const sessionItems = (await api("GET", path)).items as {
    threadId: string;
    item: { id: string; kind: string; childThreadId?: string; description?: string };
  }[];
  const parent = sessionItems.find((entry) => entry.item.kind === "user_message");
  const outer = sessionItems.find(
    (entry) => entry.item.kind === "subagent" && entry.threadId === parent?.threadId,
  );
  const nested = sessionItems.find(
    (entry) => entry.item.kind === "subagent" && entry.threadId === outer?.item.childThreadId,
  );
  expect(parent).toBeTruthy();
  expect(outer?.item.childThreadId).toBeTruthy();
  expect(nested?.item.description).toBe(first);
  for (let i = 0; i < 50; i++) await message(`needle986 root986 result ${i}`, childSessionId);
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/search?q=needle986`);
  await expect(rows).toHaveCount(50);
  const second = page.waitForResponse(
    (r) =>
      r.url().includes("/api/search/transcripts?") && new URL(r.url()).searchParams.has("cursor"),
  );
  await page.getByRole("button", { name: /더 불러오기|Load more/i }).click();
  const { hits } = await (await second).json();
  expect(hits).toMatchObject([
    {
      sessionId: childSessionId,
      threadId: outer?.item.childThreadId,
      itemId: nested?.item.id,
      anchorItemId: outer?.item.id,
      kind: "subagent",
    },
  ]);
  expect(hits[0]?.snippet).toContain(first);
  await expect(rows).toHaveCount(51);
  expect(new Set(await rows.evaluateAll((es) => es.map((e) => e.getAttribute("href")))).size).toBe(
    51,
  );
  await expect(rows.last().locator("mark")).toHaveText("Needle986");
  await expect(rows.last().locator("b")).toHaveCount(0);
  await expect(rows.last()).toContainText(first);
  const chips = page.getByTestId("search-location-chips");
  await chips.getByRole("button", { name: /Subagent/ }).click();
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText(first);
  await chips.getByRole("button", { name: /Prompt/ }).click();
  await expect(rows).toHaveCount(50);
  await expect(results).not.toContainText(first);
  await chips.getByRole("button", { name: /전체 위치|All locations/ }).click();
  await rows.last().scrollIntoViewIfNeeded();
  const scroll = () => results.evaluate((el) => el.closest(".overflow-y-auto")?.scrollTop);
  const before = await scroll();
  expect(before).toBeGreaterThan(0);
  const cdp = await delayResponses(page);
  const refresh = page.waitForRequest((r) => r.url().includes("/api/search/transcripts?"));
  await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
  const pending = await refresh;
  await expect(rows).toHaveCount(51);
  expect(await scroll()).toBe(before);
  expect(pending.existingResponse()).toBeNull();
  await rows.last().click();
  await expect(page).toHaveURL(
    (u) =>
      u.pathname === path &&
      u.searchParams.get("item") === outer?.item.id &&
      u.searchParams.get("thread") === outer?.item.childThreadId &&
      u.searchParams.get("threadItem") === nested?.item.id,
  );
  await cdp.detach();
  await expect(results).not.toBeAttached();
  await expect(
    page.getByRole("complementary").locator('[data-focused="true"]').filter({ hasText: first }),
  ).toBeVisible();
  await page.goBack();
  await page
    .getByRole("searchbox", { name: /^(대화 기록 검색|Search transcripts)$/ })
    .fill("root986");
  await expect(rows).toHaveCount(50);
  await page.getByRole("button", { name: /더 불러오기|Load more/i }).click();
  await expect(rows).toHaveCount(51);
  await expect(rows.last()).toContainText("root986 parent prompt");
  await rows.last().click();
  await expect(page).toHaveURL(
    (u) =>
      u.pathname === path &&
      u.searchParams.get("item") === parent?.item.id &&
      !u.searchParams.has("thread"),
  );
  await expect(
    page.locator('[data-focused="true"]').filter({ hasText: "root986 parent prompt" }),
  ).toBeVisible();
});

test("a hidden background search tab reflects rename, pin, archive and restore on return", async ({
  page,
  desk,
}) => {
  const { api, sessionId, project, message, rows, server } = desk;
  const path = `/sessions/${sessionId}`;
  await message("live986");
  await api("PATCH", path, { title: "before rename" });
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/search?q=live986&archived=false`);
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("before rename");
  const workTab = await page.context().newPage();
  try {
    await workTab.goto(`${server.url}/`);
    await workTab.bringToFront();
    await setPageHidden(page, true);
    expect(await page.evaluate(() => [document.hidden, document.visibilityState])).toEqual([
      true,
      "hidden",
    ]);
    await api("PATCH", path, { title: "after rename" });
    await api("PATCH", `/projects/${project.id}`, { pinned: true });
    expect(await api("GET", `/projects/${project.id}`)).toMatchObject({ pinned: true });
    await api("POST", `${path}/archive`, {});
    expect(await page.evaluate(() => document.hidden)).toBe(true);
    const snapshotRefresh = page.waitForResponse(
      (r) => r.url().endsWith("/api/snapshot") && r.ok(),
    );
    const searchRefresh = page.waitForResponse(
      (r) => r.url().includes("/api/search/transcripts?") && r.ok(),
    );
    await page.bringToFront();
    await setPageHidden(page, false);
    expect(await page.evaluate(() => [document.hidden, document.visibilityState])).toEqual([
      false,
      "visible",
    ]);
    await Promise.all([snapshotRefresh, searchRefresh]);
    await expect(
      page.getByRole("region", { name: /고정된 프로젝트|Pinned projects/ }),
    ).toContainText(project.name);
    const empty = page.getByText(/^(일치하는 결과 없음|No matches)$/);
    await expect(empty).toBeVisible();
    await expect(rows).toHaveCount(0);
    await page.locator("#search-archived").click();
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText("after rename");
    await expect(rows.first()).toContainText(/보관됨|Archived/);
    await page.locator("#search-archived").click();
    await expect(empty).toBeVisible();
    await workTab.bringToFront();
    await setPageHidden(page, true);
    expect(await page.evaluate(() => document.hidden)).toBe(true);
    await api("POST", `${path}/unarchive`, {});
    expect(await page.evaluate(() => document.hidden)).toBe(true);
    const restoreSnapshot = page.waitForResponse(
      (r) => r.url().endsWith("/api/snapshot") && r.ok(),
    );
    const restoreSearch = page.waitForResponse(
      (r) => r.url().includes("/api/search/transcripts?") && r.ok(),
    );
    await page.bringToFront();
    await setPageHidden(page, false);
    expect(await page.evaluate(() => document.hidden)).toBe(false);
    await Promise.all([restoreSnapshot, restoreSearch]);
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText("after rename");
    await expect(rows.first()).not.toContainText(/보관됨|Archived/);
  } finally {
    await workTab.close();
  }
});

test("switches project, role and query without retaining previous results or location chips", async ({
  page,
  desk,
}) => {
  const { api, project, create, message, rows, results, server } = desk;
  const folder = join(server.userHome, "other986");
  mkdirSync(folder);
  const other = (await api("POST", "/projects", { source: { type: "local", path: folder } }))
    .project;
  await message("검색 task986");
  await message("검색 chat986", await create(project.id, "pm", "PM session"));
  await message("검색 other986", await create(other.id, "agent", "other session"));
  await page.goto(server.launchUrl);
  const response = page.waitForResponse(
    (r) =>
      r.url().includes("/api/search/transcripts?") &&
      new URL(r.url()).searchParams.get("q") === "검색",
  );
  await page.goto(`${server.url}/search?q=검색`);
  expect((await (await response).json()).hits).toHaveLength(3);
  await expect(rows).toHaveCount(3);
  const chips = page.getByTestId("search-location-chips");
  await chips.getByRole("button", { name: /Prompt/ }).click();
  await expect(chips.getByRole("button", { name: /Prompt/ })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  const cdp = await delayResponses(page);
  const select = async (name: RegExp, option: string | RegExp, key: string, value: string) => {
    await page.getByRole("combobox", { name }).click();
    const request = page.waitForRequest(
      (r) =>
        r.url().includes("/api/search/transcripts?") &&
        new URL(r.url()).searchParams.get(key) === value,
    );
    await page.getByRole("option", { name: option, exact: true }).click();
    const pending = await request;
    await expect(rows).toHaveCount(0);
    expect(pending.existingResponse()).toBeNull();
  };
  await select(/프로젝트|Project/, project.name, "projectId", project.id);
  await expect(rows).toHaveCount(2);
  await expect(chips.getByRole("button", { name: /전체 위치|All locations/ })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(results).not.toContainText("other986");
  await select(/역할|Role/, /프로젝트 대화|Project chat/, "role", "pm");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("chat986");
  await select(/역할|Role/, /작업|Tasks/, "role", "agent");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("task986");
  await select(/프로젝트|Project/, other.name, "projectId", other.id);
  await expect(rows.first()).toContainText("other986");
  await expect(results).not.toContainText("task986");
  await cdp.detach();
  await page
    .getByRole("searchbox", { name: /^(대화 기록 검색|Search transcripts)$/ })
    .fill("absent986");
  await expect(rows).toHaveCount(0);
  await expect(page.getByText(/^(일치하는 결과 없음|No matches)$/)).toBeVisible();
});

test("recovers after offline and separates browser cookie reauthentication from bearer restart", async ({
  browser,
  page,
  desk,
}) => {
  const { message, rows, server } = desk;
  await message("restart986 before");
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/search?q=restart986`);
  await expect(rows).toHaveCount(1);
  await page.context().setOffline(true);
  await expect(rows).toHaveCount(0);
  await expect(page.getByText(/^(오프라인|Offline)$/).first()).toBeVisible();
  await expect(page.getByTestId("unauthorized")).toHaveCount(0);
  await page.context().setOffline(false);
  await expect(rows).toHaveCount(1);
  await page.context().clearCookies();
  const cookieDenied = page.waitForResponse(
    (r) => r.url().includes("/api/search/transcripts?") && r.status() === 401,
  );
  await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
  await cookieDenied;
  await expect(page.getByTestId("unauthorized")).toBeVisible();
  await expect(page.getByText(/^(오프라인|Offline)$/)).toHaveCount(0);
  await expect(rows).toHaveCount(0);
  await page.goto(`${server.url}/search?q=restart986&token=${server.token}`);
  await expect(page).toHaveURL(
    (u) =>
      u.origin === new URL(server.url).origin &&
      u.pathname === "/search" &&
      u.searchParams.get("q") === "restart986" &&
      !u.searchParams.has("token"),
  );
  await expect(rows).toHaveCount(1);
  const bearerContext = await browser.newContext({
    extraHTTPHeaders: { authorization: `Bearer ${server.token}` },
  });
  try {
    const bearerPage = await bearerContext.newPage();
    const bearerRows = bearerPage.getByTestId("search-results-list").getByRole("link");
    await bearerPage.goto(`http://127.0.0.1:${new URL(server.url).port}/search?q=restart986`);
    await expect(bearerRows).toHaveCount(1);
    const previous = server.url;
    await server.restart();
    expect(server.url).not.toBe(previous);
    await message("restart986 after");
    expect(
      await page.evaluate(async () => {
        const res = await fetch("/api/search/transcripts?q=restart986", {
          credentials: "include",
        });
        return res.status;
      }),
    ).toBe(403);
    await expect(rows).toHaveCount(0);
    await page.goto(`${server.url}/search?q=restart986&token=${server.token}`);
    await expect(page).toHaveURL(
      (u) =>
        u.origin === new URL(server.url).origin &&
        u.pathname === "/search" &&
        u.searchParams.get("q") === "restart986" &&
        !u.searchParams.has("token"),
    );
    await expect(page.getByTestId("unauthorized")).toHaveCount(0);
    await expect(rows).toHaveCount(2);
    await expect(rows.first()).toContainText("restart986 after");
    await expect(rows.last()).toContainText("restart986 before");
    const bearerRecovered = bearerPage.waitForResponse(
      (r) => r.url().includes("/api/search/transcripts?") && r.ok(),
    );
    await bearerPage.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
    expect((await (await bearerRecovered).json()).hits).toHaveLength(2);
    await expect(bearerRows).toHaveCount(2);
    await expect(bearerRows.first()).toContainText("restart986 after");
    await expect(bearerRows.last()).toContainText("restart986 before");
  } finally {
    await bearerContext.close();
  }
});

test("device revocation yields a real 401 and reauthentication instead of offline", async ({
  page,
  desk,
}) => {
  const { api, message, rows, server } = desk;
  await message("private986");
  const scope = "mobile:readonly";
  const { code } = await api("POST", "/network/mobile-pair", { scope, allowLoopback: true });
  const { sessionToken, boundHost } = await api("POST", "/auth/pair/exchange", {
    scope,
    code,
    deviceName: "search986",
  });
  await page.setExtraHTTPHeaders({ authorization: `Bearer ${sessionToken}` });
  expect(boundHost).toBe(`127.0.0.1:${new URL(server.url).port}`);
  let revokeBeforeSearch = false;
  const revokedBeforeForward: string[] = [];
  const proxy = await startLoopbackProxy({
    target: `http://${boundHost}`,
    onRequest: async (ctx) => {
      if (!revokeBeforeSearch || ctx.method !== "GET") return undefined;
      if (ctx.pathname !== "/api/search/transcripts" || !ctx.url.includes("?")) return undefined;
      revokeBeforeSearch = false;
      await api("DELETE", "/network/devices");
      revokedBeforeForward.push(ctx.url);
      return undefined;
    },
  });
  try {
    const searchUrl = proxy.rewriteUrl(`http://${boundHost}/search?q=private986`);
    expect(new URL(searchUrl).origin).toBe(proxy.origin);
    await page.goto(searchUrl);
    await expect(rows.first()).toContainText("private986");
    const denied = page.waitForResponse(
      (r) => r.url().includes("/api/search/transcripts?") && r.status() === 401,
    );
    revokeBeforeSearch = true;
    await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
    await denied;
    expect(revokedBeforeForward).toHaveLength(1);
    await expect(page.getByTestId("unauthorized")).toBeVisible();
    await expect(page.getByText(/^(오프라인|Offline)$/)).toHaveCount(0);
    await expect(rows).toHaveCount(0);
  } finally {
    revokeBeforeSearch = false;
    await proxy.close();
  }
});
test("search dialog can find a provider beyond the first page and open its result by keyboard", async ({
  page,
  desk,
}) => {
  const { api, create, project, message, server } = desk;
  await api("PATCH", "/settings", { appearance: { language: "ko" } });
  const olderId = await create(project.id, "agent", "older-session", "claude");
  await message("older861 filter861", olderId);
  for (let i = 0; i < 50; i++) await message(`filter861 result ${i}`);
  await page.goto(server.launchUrl);
  await page.getByRole("button", { name: "최근 대화", exact: true }).click();
  await page.getByRole("button", { name: "전체 검색", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "전체 대화 기록 검색" });
  const field = dialog.getByRole("searchbox");
  const rows = dialog.getByTestId("search-results-list").getByRole("link");
  await field.fill("filter861");
  await expect(rows).toHaveCount(50);
  await dialog.getByRole("combobox", { name: "프로바이더" }).click();
  await page.getByRole("option", { name: /claude/i }).click();
  await expect(rows).toHaveCount(0);
  await expect(dialog.getByText(/불러온 결과만/)).toBeVisible();
  await expect(dialog.getByText("일치하는 결과 없음")).toHaveCount(0);
  await dialog.getByRole("button", { name: /더 불러오기|이전/ }).click();
  await expect(rows).toHaveCount(1);
  await field.press("ArrowDown");
  await expect(rows.first()).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(new RegExp(`/sessions/${olderId}`));
  await expect(dialog).toHaveCount(0);
});
