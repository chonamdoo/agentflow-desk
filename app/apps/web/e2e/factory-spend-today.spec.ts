import { renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { FactorySpendToday } from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import { type ProxiedServer, proxyServer } from "./support/proxied-server";

let server: ProxiedServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await proxyServer(await startFactoryServer());
});

test.afterAll(async () => {
  await server?.stop();
});

test("renders real factory costs and distinguishes a synthetic null from unverified cost", async ({
  page,
}) => {
  const pageErrors: string[] = [];
  const consoleErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error" && !msg.text().includes("501 (Not Implemented)")) {
      consoleErrors.push(msg.text());
    }
  });

  const { id } = await openFactoryProject(server, page);
  const headers = { authorization: `Bearer ${server.token}` };
  const api = `${server.url}/api/projects/${id}`;
  const work = `${server.url}/projects/${id}?tab=work`;
  const view = `${server.url}/projects/${id}/factory/view`;
  const panel = page.getByTestId("factory-panel");
  const spendStat = page.getByTestId("factory-view-stats").locator('[data-stat="spend"]');

  async function checkCost(value: number) {
    await expect
      .poll(async () => {
        const res = await page.request.get(`${api}/factory`, { headers });
        expect(res.status()).toBe(200);
        const data = await res.json();
        if (data.worker?.attached !== true || typeof data.loop?.loop?.lastPassAt !== "string")
          return null;
        const spend = data.loop.loop.spendToday;
        return { raw: spend, decoded: FactorySpendToday.parse(spend) };
      })
      .toEqual({ raw: value, decoded: value });
  }

  async function tick(summary: { usd: number } | { usd: null; usd_missing: number }) {
    const path = join(server.afStateDir, "cost.json");
    writeFileSync(`${path}.tmp`, JSON.stringify(summary));
    renameSync(`${path}.tmp`, path);
    const res = await page.request.post(`${api}/factory/tick`, { headers, data: {} });
    expect(res.ok(), await res.text()).toBe(true);
  }

  try {
    const vision = await page.request.put(`${api}/vision`, {
      headers,
      data: { vision: "# Vision\n- Keep daily spend bounded\n" },
    });
    expect(vision.status(), await vision.text()).toBe(200);
    const mode = await page.request.put(`${api}/autonomy`, {
      headers,
      data: { mode: "software_factory", limits: { dailyBudgetUsd: 25 } },
    });
    expect(mode.status(), await mode.text()).toBe(200);

    await test.step("real server starts at zero", async () => {
      await checkCost(0);
      await page.goto(work);
      await expect(panel).toBeVisible();
      await expect(panel).toContainText("$0.00 / $25");
      await expect(panel).toContainText("$0.00 spent today");
    });

    await test.step("the guide opens at its text from the work tab and closes", async () => {
      const guide = page.getByTestId("factory-guide");
      await expect(guide).toHaveCount(0);
      await panel.getByTestId("factory-guide-open").click();
      await expect(guide.getByTestId("factory-guide-section").first()).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(guide).toHaveCount(0);
      await panel.getByTestId("factory-guide-open").click();
      await expect(guide.getByTestId("factory-guide-section").first()).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(guide).toHaveCount(0);
    });

    await test.step("real tick publishes 12.50 to both views", async () => {
      await tick({ usd: 12.5 });
      await checkCost(12.5);
      await page.goto(work);
      await expect(panel).toBeVisible();
      await expect(panel).toContainText("$13 / $25");
      await expect(panel).toContainText("$13 spent today");
      await page.goto(view);
      await expect(spendStat).toBeVisible();
      await expect(spendStat).toContainText("$13");
      await expect(spendStat).toContainText("of $25");
    });

    await test.step("synthetic null response reaches the same view without changing persisted spend", async () => {
      let injected = 0;
      const restoreSpend = server.onPageRequest(`/api/projects/${id}/factory`, async (ctx) => {
        const { status, headers, json } = await ctx.forward();
        expect(status).toBe(200);
        const payload = json<{ loop: { loop: { spendToday: number | null } } }>();
        expect(payload.loop.loop.spendToday).toBe(12.5);
        payload.loop.loop.spendToday = null;
        injected++;
        return { status, headers, json: payload };
      });
      try {
        await page.reload();
        await expect(spendStat).toBeVisible();
        await expect(spendStat).toContainText("$0.00");
        await expect(spendStat).toContainText("of $25");
        expect(injected).toBeGreaterThan(0);
      } finally {
        restoreSpend();
      }
      await checkCost(12.5);
    });

    await test.step("unverified cost blocks new work on real server", async () => {
      await tick({ usd: null, usd_missing: 1 });
      await page.reload();
      await expect(page.getByTestId("factory-view-start-throttle")).toContainText("cost_unknown");
      await expect(spendStat).toContainText("비용 미확인");
      await page.goto(work);
      await expect(page.getByTestId("factory-start-throttle")).toContainText("usd_missing");
    });
    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
  } finally {
    const reset = await page.request.put(`${api}/autonomy`, { headers, data: { mode: "manual" } });
    expect(reset.ok(), await reset.text()).toBe(true);
  }
});
