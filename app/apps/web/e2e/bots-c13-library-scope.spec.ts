import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";
import { closeSidebarActions, openSidebarActions } from "./support/sidebar-actions";

async function api<T>(
  server: E2eServer,
  page: Page,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  expect(res.status(), `${method} ${path}: ${await res.text()}`).toBeLessThan(300);
  return (await res.json()) as T;
}

function withDb(home: string, body: (db: DatabaseSync) => void): void {
  const db = new DatabaseSync(join(home, "agentflow.db"), { timeout: 5_000 });
  try {
    body(db);
  } finally {
    db.close();
  }
}

async function assertUnlocked(page: Page) {
  const snapStatus = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(snapStatus).toBe(200);
  const bodyText = await page.evaluate(() => document.body?.textContent ?? "");
  expect(bodyText).not.toContain("Nara is locked");
}

async function switchProductTheme(
  page: Page,
  serverUrl: string,
  headers: Record<string, string>,
  target: "dark" | "light",
) {
  const isDarkNow = await page.evaluate(() => document.documentElement.classList.contains("dark"));
  if ((target === "dark" && !isDarkNow) || (target === "light" && isDarkNow)) {
    const toggleBtn = (await openSidebarActions(page))
      .getByRole("button", { name: /^(라이트 테마|다크 테마|Light theme|Dark theme)$/i })
      .first();
    await expect(toggleBtn).toBeVisible({ timeout: 10_000 });
    await toggleBtn.click();
    await closeSidebarActions(page);
  }
  await expect
    .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")), {
      timeout: 10_000,
    })
    .toBe(target === "dark");
  await expect
    .poll(
      async () => {
        const res = await fetch(`${serverUrl}/api/settings`, { headers });
        if (!res.ok) return "";
        const j = (await res.json()) as { appearance?: { theme?: string } };
        return j.appearance?.theme ?? "";
      },
      { timeout: 10_000 },
    )
    .toBe(target);
}

test("C13-DEFECT-2 (#979 / #1333): real-server bot libraryEntries isolation across Bot A, Bot B, and Empty Bot with 0 cross-bot /bundle requests", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ useAfStub: true });
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";

  try {
    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    expect(
      (
        await fetch(`${server.url}/api/setup/complete`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({}),
        })
      ).status,
    ).toBeLessThan(300);

    expect(
      (
        await fetch(`${server.url}/api/settings`, {
          method: "PATCH",
          headers: authHeaders,
          body: JSON.stringify({ appearance: { theme: "dark", language: "ko" } }),
        })
      ).status,
    ).toBeLessThan(300);

    const createBot = async (slug: string, displayName: string, role: string) => {
      const res = await fetch(`${server.url}/api/bots`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ slug, displayName, role }),
      });
      expect(res.status).toBeLessThan(300);
      const j = (await res.json()) as { bot?: { botId: string }; botId?: string };
      return j.bot?.botId ?? j.botId ?? "";
    };

    const botA = await createBot("c13-alpha", "Alpha Scoped Bot", "Alpha reports");
    const botB = await createBot("c13-beta", "Beta Scoped Bot", "Beta reports");
    const botEmpty = await createBot("c13-empty", "Empty Scoped Bot", "No pages");
    expect(botA).not.toBe("");
    expect(botB).not.toBe("");
    expect(botEmpty).not.toBe("");

    const createPage = async (botId: string, pageId: string, title: string, marker: string) => {
      const res = await fetch(`${server.url}/api/bots/${encodeURIComponent(botId)}/pages`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          pageId,
          title,
          sourceKind: "html_subset",
          htmlSource: `<section><h2>${title}</h2><p>${marker}</p></section>`,
          dataSnapshot: {
            columns: [
              { key: "metric", label: "Metric", dataType: "string" },
              { key: "val", label: "Value", dataType: "number" },
            ],
            rows: [{ metric: marker, val: 1 }],
          },
        }),
      });
      expect(res.status).toBe(201);
    };

    await createPage(botA, "pg-c13-alpha", "Alpha Unique Page", "ALPHA_ONLY_MARKER");
    await createPage(botB, "pg-c13-beta", "Beta Unique Page", "BETA_ONLY_MARKER");

    const globalLibRes = await fetch(`${server.url}/api/bots/library`, { headers: authHeaders });
    expect(globalLibRes.status).toBe(200);
    const globalLib = (await globalLibRes.json()) as { entries?: { id: string; botId: string }[] };
    expect((globalLib.entries ?? []).length).toBeGreaterThanOrEqual(2);

    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await ctx.newPage();
    const bundleRequests: string[] = [];
    page.on("request", (req) => {
      const pathname = new URL(req.url()).pathname;
      if (pathname.includes("/bundle")) {
        bundleRequests.push(pathname);
      }
    });

    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    await page.goto(`${server.url}/bots/${encodeURIComponent(botA)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);
    await expect(page.getByText("Alpha Unique Page")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("Beta Unique Page")).toHaveCount(0);

    await page.getByText("Alpha Unique Page").click();
    await expect(page.getByTestId("bot-pages-viewer")).toBeVisible({ timeout: 15_000 });
    expect(bundleRequests).toContain(`/api/bots/${botA}/pages/pg-c13-alpha/bundle`);

    await switchProductTheme(page, server.url, authHeaders, "dark");
    if (evidDir) {
      await page.screenshot({ path: join(evidDir, "c13-bot-a-isolated-dark.png") });
    }

    await page.goto(`${server.url}/bots/${encodeURIComponent(botB)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);
    await expect(page.getByText("Beta Unique Page")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("Alpha Unique Page")).toHaveCount(0);
    await expect(page.getByTestId("bot-pages-viewer")).toHaveCount(0);

    await switchProductTheme(page, server.url, authHeaders, "light");
    if (evidDir) {
      await page.screenshot({ path: join(evidDir, "c13-bot-b-isolated-light.png") });
    }

    await page.goto(`${server.url}/bots/${encodeURIComponent(botEmpty)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);
    await page.waitForTimeout(400);
    await expect(page.getByText("Alpha Unique Page")).toHaveCount(0);
    await expect(page.getByText("Beta Unique Page")).toHaveCount(0);

    const invalidCrossBotBundles = bundleRequests.filter(
      (p) =>
        p.includes(`/api/bots/${botB}/pages/pg-c13-alpha/`) ||
        p.includes(`/api/bots/${botEmpty}/pages/pg-c13-alpha/`) ||
        p.includes(`/api/bots/${botEmpty}/pages/pg-c13-beta/`),
    );
    expect(invalidCrossBotBundles).toEqual([]);

    if (evidDir) {
      writeFileSync(
        join(evidDir, "c13-library-scope-evidence.json"),
        `${JSON.stringify(
          {
            botA,
            botB,
            botEmpty,
            globalLibraryCount: (globalLib.entries ?? []).length,
            botBIsolatedInBotA: true,
            botAIsolatedInBotB: true,
            emptyBotIsolated: true,
            bundleRequests,
            invalidCrossBotBundles,
          },
          null,
          2,
        )}\n`,
      );
    }

    await ctx.close();
  } finally {
    await server.stop();
  }
});

test("switching bots in the sidebar and back shows the newest conversation without reloading the page data", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ env: withClaudeDiscovery });
  try {
    await page.setViewportSize({ width: 1280, height: 720 });
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await api(server, page, "PATCH", "/settings", { appearance: { language: "ko" } });
    for (const [botId, name] of [
      ["switch-a", "Alpha Switch"],
      ["switch-b", "Beta Switch"],
    ] as const) {
      await api(server, page, "POST", "/bots", {
        botId,
        slug: botId,
        displayName: name,
        role: "switch check",
        agentHarness: "claude",
        model: discoveredModel,
      });
    }
    const t0 = Date.now() - 10_000;
    withDb(server.home, (db) => {
      for (const [botId, convId, msgId, text] of [
        ["switch-a", "conv-a-1", "m-a-1", "Alpha first conversation"],
        ["switch-b", "conv-b-1", "m-b-1", "Beta first conversation"],
      ] as const) {
        db.prepare(
          "INSERT OR IGNORE INTO bot_conversations (conversation_id, bot_id, created_at, updated_at) VALUES (?, ?, ?, ?)",
        ).run(convId, botId, t0, t0);
        db.prepare(
          "INSERT OR IGNORE INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at) VALUES (?, ?, ?, 1, 'assistant', ?, ?)",
        ).run(msgId, convId, botId, text, t0);
        db.prepare(
          "INSERT OR IGNORE INTO bot_page (message_id, bot_id, conversation_id) VALUES (?, ?, ?)",
        ).run(msgId, botId, convId);
      }
    });

    await page.goto(`${server.url}/bots/switch-a`);
    await expect(page.getByText("Alpha first conversation")).toBeVisible({ timeout: 30_000 });

    const hydrationPaths: string[] = [];
    const alphaMessageUrls: string[] = [];
    page.on("request", (req) => {
      const parsed = new URL(req.url());
      if (
        parsed.pathname === "/api/bots/status" ||
        parsed.pathname === "/api/bots" ||
        parsed.pathname === "/api/bots/rooms" ||
        parsed.pathname === "/api/bots/library"
      ) {
        hydrationPaths.push(parsed.pathname);
      }
      if (parsed.pathname === "/api/bots/switch-a/messages") {
        alphaMessageUrls.push(`${parsed.pathname}${parsed.search}`);
      }
    });

    const sidebar = page.getByTestId("sidebar-bots-section");
    await sidebar.getByRole("link", { name: /Beta Switch/ }).click();
    await expect(page.getByText("Beta first conversation")).toBeVisible({ timeout: 30_000 });

    const t1 = Date.now();
    withDb(server.home, (db) => {
      db.prepare(
        "INSERT OR IGNORE INTO bot_conversations (conversation_id, bot_id, created_at, updated_at) VALUES ('conv-a-2', 'switch-a', ?, ?)",
      ).run(t1, t1);
      db.prepare(
        "INSERT OR IGNORE INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at) VALUES ('m-a-2', 'conv-a-2', 'switch-a', 1, 'assistant', 'Alpha second conversation', ?)",
      ).run(t1);
      db.prepare(
        "INSERT OR IGNORE INTO bot_page (message_id, bot_id, conversation_id) VALUES ('m-a-2', 'switch-a', 'conv-a-2')",
      ).run();
    });

    await sidebar.getByRole("link", { name: /Alpha Switch/ }).click();
    await expect(page.getByText("Alpha second conversation")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByText("Alpha first conversation")).toHaveCount(0);
    expect(hydrationPaths).toEqual([]);
    expect(alphaMessageUrls.length).toBeGreaterThanOrEqual(1);
    for (const rawUrl of alphaMessageUrls) {
      expect(new URL(rawUrl, "http://localhost").searchParams.get("conversationId")).toBeNull();
    }
  } finally {
    await server.stop();
  }
});
