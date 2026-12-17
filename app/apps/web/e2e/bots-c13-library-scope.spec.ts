import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

async function assertUnlocked(page: Page) {
  const snapStatus = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(snapStatus).toBe(200);
  const bodyText = await page.evaluate(() => document.body?.textContent ?? "");
  expect(bodyText).not.toContain("AgentFlow is locked");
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
