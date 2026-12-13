import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test as base, expect, type Page } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const test = base.extend<{ desk: Awaited<ReturnType<typeof setup>> }>({
  desk: async ({ page }, use) => {
    const server = await startE2eServer();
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
  const create = async (projectId: string, role: string, purpose: string) => {
    const { sessionId } = await api("POST", "/sessions", {
      projectId,
      provider: "codex",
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

const first = "<b>Needle986</b> oldest";
function seedChild(
  server: E2eServer,
  sessionId: string,
  root: { threadId: string; turnId: string },
) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  const now = new Date().toISOString();
  try {
    db.exec("PRAGMA busy_timeout = 5000; BEGIN IMMEDIATE");
    db.prepare(`INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
      VALUES (?, 'child986', ?, 'card986', ?)`).run(sessionId, root.threadId, now);
    db.prepare(`INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
      VALUES (?, 'turn986', 'child986', 'completed', ?, ?)`).run(sessionId, now, now);
    const insert =
      db.prepare(`INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
      VALUES (?, ?, ?, ?, ?, ?, 'completed', ?, ?, ?)`);
    const card = {
      id: "card986",
      kind: "subagent",
      status: "completed",
      childThreadId: "child986",
      description: "Child review",
    };
    const reply = { id: "reply986", kind: "assistant_message", status: "completed", text: first };
    insert.run(
      sessionId,
      card.id,
      root.threadId,
      root.turnId,
      2,
      card.kind,
      JSON.stringify(card),
      now,
      now,
    );
    insert.run(
      sessionId,
      reply.id,
      "child986",
      "turn986",
      0,
      reply.kind,
      JSON.stringify(reply),
      now,
      now,
    );
    db.exec("COMMIT");
  } finally {
    db.close();
  }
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

test("keeps all 51 rows on focus and opens the second-page child at its exact item", async ({
  page,
  desk,
}) => {
  const { api, sessionId, message, rows, results, server, create, project } = desk;
  const path = `/sessions/${sessionId}`;
  await message("root986 parent prompt");
  const parent = (await api("GET", path)).items[0];
  seedChild(server, sessionId, parent);
  const sibling = await create(project.id, "agent", "newer matches");
  for (let i = 0; i < 50; i++) await message(`needle986 root986 result ${i}`, sibling);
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
      sessionId,
      snippet: first,
      threadId: "child986",
      itemId: "reply986",
      anchorItemId: "card986",
    },
  ]);
  await expect(rows).toHaveCount(51);
  expect(new Set(await rows.evaluateAll((es) => es.map((e) => e.getAttribute("href")))).size).toBe(
    51,
  );
  await expect(rows.last().locator("mark")).toHaveText("Needle986");
  await expect(rows.last().locator("b")).toHaveCount(0);
  await expect(rows.last()).toContainText(first);
  const chips = page.getByTestId("search-location-chips");
  await chips.getByRole("button", { name: /Reply/ }).click();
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
      u.searchParams.get("item") === "card986" &&
      u.searchParams.get("thread") === "child986" &&
      u.searchParams.get("threadItem") === "reply986",
  );
  await cdp.detach();
  await expect(results).not.toBeAttached();
  await expect(
    page
      .getByRole("complementary")
      .locator('[data-focused="true"]')
      .filter({ hasText: "Needle986 oldest" }),
  ).toBeVisible();
  await page.goBack();
  await page.getByRole("searchbox").fill("root986");
  await expect(rows).toHaveCount(50);
  await page.getByRole("button", { name: /더 불러오기|Load more/i }).click();
  await expect(rows).toHaveCount(51);
  await expect(rows.last()).toContainText("root986 parent prompt");
  await rows.last().click();
  await expect(page).toHaveURL(
    (u) =>
      u.pathname === path &&
      u.searchParams.get("item") === parent.item.id &&
      !u.searchParams.has("thread"),
  );
  await expect(
    page.locator('[data-focused="true"]').filter({ hasText: "root986 parent prompt" }),
  ).toBeVisible();
});

test("an open search reflects rename, pin, archive and restore", async ({ page, desk }) => {
  const { api, sessionId, project, message, rows, server } = desk;
  const path = `/sessions/${sessionId}`;
  await message("live986");
  await api("PATCH", path, { title: "before rename" });
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/search?q=live986&archived=false`);
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("before rename");
  await api("PATCH", path, { title: "after rename" });
  await expect(rows.first()).toContainText("after rename");
  await api("PATCH", `/projects/${project.id}`, { pinned: true });
  expect(await api("GET", `/projects/${project.id}`)).toMatchObject({ pinned: true });
  await expect(page.getByRole("region", { name: /고정된 프로젝트|Pinned projects/ })).toContainText(
    project.name,
  );
  await expect(rows.first()).toContainText("after rename");
  const empty = page.getByText(/^(일치하는 결과 없음|No matches)$/);
  await api("POST", `${path}/archive`, {});
  await expect(empty).toBeVisible();
  await expect(rows).toHaveCount(0);
  await page.locator("#search-archived").click();
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText(/보관됨|Archived/);
  await page.locator("#search-archived").click();
  await expect(empty).toBeVisible();
  await api("POST", `${path}/unarchive`, {});
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).not.toContainText(/보관됨|Archived/);
});

test("switches project, role and query without retaining previous results", async ({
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
  await page.getByRole("searchbox").fill("absent986");
  await expect(rows).toHaveCount(0);
  await expect(page.getByText(/^(일치하는 결과 없음|No matches)$/)).toBeVisible();
});

test("recovers the same open query after offline and a real server restart", async ({
  page,
  desk,
}) => {
  const { message, rows, server } = desk;
  await message("restart986 before");
  await page.setExtraHTTPHeaders({ authorization: `Bearer ${server.token}` });
  await page.goto(`http://127.0.0.1:${new URL(server.url).port}/search?q=restart986`);
  await expect(rows).toHaveCount(1);
  await page.context().setOffline(true);
  await expect(rows).toHaveCount(0);
  await expect(page.getByText(/^(오프라인|Offline)$/).first()).toBeVisible();
  await expect(page.getByTestId("unauthorized")).toHaveCount(0);
  await page.context().setOffline(false);
  await expect(rows).toHaveCount(1);
  const previous = server.url;
  await server.restart();
  expect(server.url).not.toBe(previous);
  await message("restart986 after");
  const recovered = page.waitForResponse(
    (r) => r.url().includes("/api/search/transcripts?") && r.ok(),
  );
  await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
  expect((await (await recovered).json()).hits).toHaveLength(2);
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText("restart986 after");
  await expect(rows.last()).toContainText("restart986 before");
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
  await page.goto(`http://${boundHost}/search?q=private986`);
  await expect(rows.first()).toContainText("private986");
  const denied = page.waitForResponse(
    (r) => r.url().includes("/api/search/transcripts?") && r.status() === 401,
  );
  await api("DELETE", "/network/devices");
  await page.evaluate(() => window.dispatchEvent(new Event("visibilitychange")));
  await denied;
  await expect(page.getByTestId("unauthorized")).toBeVisible();
  await expect(page.getByText(/^(오프라인|Offline)$/)).toHaveCount(0);
  await expect(rows).toHaveCount(0);
});
