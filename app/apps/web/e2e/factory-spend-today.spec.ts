import { execFileSync } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { FactoryLimits, FactorySpendToday, FactoryStatus } from "@codeden/contracts";
import { expect, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

function makeGitRepo(dir: string) {
  execFileSync("git", ["init", "-q", "-b", "main", dir]);
  execFileSync("git", ["config", "user.name", "Spend Today E2E"], { cwd: dir });
  execFileSync("git", ["config", "user.email", "spend-e2e@example.invalid"], { cwd: dir });
  writeFileSync(join(dir, "README.md"), "# Spend Today E2E\n");
  execFileSync("git", ["add", "README.md"], { cwd: dir });
  execFileSync("git", ["commit", "-m", "chore: init"], { cwd: dir });
}

function makeStatusPayload(projectId: string, spendToday: unknown): Record<string, unknown> {
  return {
    projectId,
    mode: "software_factory",
    experimental: true,
    loopState: "idle",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 25 } }),
    tuning: {},
    spendToday,
    mergesToday: 0,
    consecutiveFailures: 0,
    activeSessions: 0,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent: [],
    visionExists: true,
    lastDigest: null,
    lastTickAt: null,
  };
}

test("real af-desk-server scalar spendToday decodes cleanly and renders in FactoryPanel & FactoryView", async ({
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

  const baseUrl = env("CODEDEN_E2E_URL");
  const token = env("CODEDEN_E2E_TOKEN");
  const authHeaders = { authorization: `Bearer ${token}` };

  const setupRes = await page.request.fetch(`${baseUrl}/api/setup/complete`, {
    method: "POST",
    headers: authHeaders,
    data: {},
  });
  expect(setupRes.status()).toBeLessThan(300);
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));

  const tmpRoot = realpathSync.native(mkdtempSync(join(tmpdir(), "af-spend-today-e2e-")));
  const repoDir = join(tmpRoot, "repo");

  try {
    makeGitRepo(repoDir);

    const createRes = await page.request.fetch(`${baseUrl}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      data: { name: "Spend Today E2E", path: repoDir, defaultBranch: "main" },
    });
    expect(createRes.status(), await createRes.text()).toBe(201);
    const { project } = (await createRes.json()) as { project: { id: string } };
    const projectId = project.id;

    const enableRes = await page.request.fetch(`${baseUrl}/api/settings`, {
      method: "PATCH",
      headers: authHeaders,
      data: { factory: { enabled: true } },
    });
    expect(enableRes.status(), await enableRes.text()).toBe(200);

    const visionRes = await page.request.fetch(`${baseUrl}/api/projects/${projectId}/vision`, {
      method: "PUT",
      headers: authHeaders,
      data: { vision: "# Vision\n- Keep daily spend bounded\n" },
    });
    expect(visionRes.status(), await visionRes.text()).toBe(200);

    const autonomyRes = await page.request.fetch(`${baseUrl}/api/projects/${projectId}/autonomy`, {
      method: "PUT",
      headers: authHeaders,
      data: { mode: "software_factory", limits: { dailyBudgetUsd: 25 } },
    });
    expect(autonomyRes.status(), await autonomyRes.text()).toBe(200);

    await page.goto(`${baseUrl}/projects/${projectId}?tab=work`);
    await expect(page.getByTestId("factory-not-connected")).toBeVisible();

    const db = new DatabaseSync(join(env("CODEDEN_E2E_HOME"), "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      db.prepare(
        `INSERT INTO factory_loops (project_id, state, loop, updated_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at`,
      ).run(
        projectId,
        "idle",
        JSON.stringify({
          mode: "software_factory",
          worker: { attached: true, reason: null },
          pausedReason: null,
          spendToday: 12.5,
          consecutiveFailures: 0,
          currentDay: "2026-12-07",
        }),
        "2026-12-07T09:00:00Z",
      );
    } finally {
      db.close();
    }

    const factoryRes = await page.request.fetch(`${baseUrl}/api/projects/${projectId}/factory`, {
      headers: authHeaders,
    });
    expect(factoryRes.status()).toBe(200);
    const factoryJson = (await factoryRes.json()) as {
      loop: { loop: { spendToday: unknown } } | null;
    };
    const liveSpendToday = factoryJson.loop?.loop.spendToday;
    expect(liveSpendToday).toBe(12.5);
    expect(FactorySpendToday.parse(liveSpendToday)).toBe(12.5);
    expect(FactorySpendToday.parse(0)).toBe(0);
    expect(FactorySpendToday.parse(null)).toBe(0);

    const parsedStatus = FactoryStatus.parse(makeStatusPayload(projectId, liveSpendToday));
    expect(parsedStatus.spendToday).toBe(12.5);

    let routedSpend: unknown = liveSpendToday;
    await page.route(`**/api/projects/${projectId}/factory`, async (route) => {
      if (route.request().method() !== "GET") {
        await route.continue();
        return;
      }
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(makeStatusPayload(projectId, routedSpend)),
      });
    });

    await page.goto(`${baseUrl}/projects/${projectId}?tab=work`);
    const panel = page.getByTestId("factory-panel");
    await expect(panel).toBeVisible();
    await expect(panel).toContainText("$13 / $25");
    await expect(panel).toContainText("$13 spent today");

    await page.goto(`${baseUrl}/projects/${projectId}/factory/view`);
    const spendStat = page.getByTestId("factory-view-stats").locator('[data-stat="spend"]');
    await expect(spendStat).toBeVisible();
    await expect(spendStat).toContainText("$13");
    await expect(spendStat).toContainText("of $25");

    routedSpend = null;
    await page.goto(`${baseUrl}/projects/${projectId}/factory/view`);
    await expect(spendStat).toBeVisible();
    await expect(spendStat).toContainText("$0.00");
    await expect(spendStat).toContainText("of $25");

    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
  } finally {
    rmSync(tmpRoot, { recursive: true, force: true });
  }
});
