import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

function seedUsageDatabases(homeDir: string, projectId: string, projectPath: string): void {
  const today = new Date().toISOString().slice(0, 10);
  const ts = `${today}T10:00:00Z`;
  const projDb = new DatabaseSync(join(homeDir, "projection.db"));
  try {
    projDb.exec(`
      CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
      CREATE TABLE IF NOT EXISTS runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
      CREATE TABLE IF NOT EXISTS cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
      CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);
    `);
    projDb
      .prepare("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, NULL)")
      .run("af-e2e-repo", projectPath);
    const insRun = projDb.prepare(
      "INSERT OR REPLACE INTO runs (project, run, origin, card_state, desired, row_json) VALUES (?, ?, ?, ?, ?, ?)",
    );
    insRun.run("af-e2e-repo", "run-e2e-done", "issue:1", "DONE", "done", "{}");
    insRun.run("af-e2e-repo", "run-e2e-unpriced", "issue:2", "PR_OPEN", "done", "{}");
    insRun.run("af-e2e-repo", "run-e2e-live", "issue:3", "DONE", "live", "{}");
  } finally {
    projDb.close();
  }

  const deskDb = new DatabaseSync(join(homeDir, "agentflow.db"));
  try {
    const insSession = deskDb.prepare(`
      INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, start_meta, af_run, af_task)
      VALUES (?, ?, 'agent', 'user', 'e2e usage', ?, 'write', 'codex', 'gpt-5.4', 'standard', 'done', ?, ?, ?, ?, ?, ?)
    `);
    insSession.run(
      "s-e2e-1a",
      projectId,
      "s-e2e-1a",
      projectPath,
      ts,
      ts,
      null,
      "run-e2e-done",
      "t-shared",
    );
    insSession.run(
      "s-e2e-1b",
      projectId,
      "s-e2e-1b",
      projectPath,
      ts,
      ts,
      null,
      "run-e2e-done",
      "t-shared",
    );
    insSession.run(
      "s-e2e-2",
      projectId,
      "s-e2e-2",
      projectPath,
      ts,
      ts,
      JSON.stringify({ afRun: "run-e2e-unpriced", afTask: "t-unpriced" }),
      null,
      null,
    );
    insSession.run(
      "s-e2e-3",
      projectId,
      "s-e2e-3",
      projectPath,
      ts,
      ts,
      null,
      "run-e2e-live",
      "t-shared",
    );

    const insUsage = deskDb.prepare(`
      INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
      VALUES (?, ?, 'th-1', ?, ?, NULL, ?, 'agent', 'user', ?, ?, 0, 0, 0, NULL, ?, ?)
    `);
    insUsage.run("s-e2e-1a", "turn-1a", projectId, "codex", "gpt-5.4", 100_000, 10_000, ts, ts);
    insUsage.run("s-e2e-1b", "turn-1b", projectId, "codex", "gpt-5.4", 80_000, 10_000, ts, ts);
    insUsage.run("s-e2e-2", "turn-2a", projectId, "codex", "gpt-5.4", 100_000, 10_000, ts, ts);
    insUsage.run(
      "s-e2e-2",
      "turn-2b",
      projectId,
      "agy",
      "mystery-e2e-model",
      80_000,
      10_000,
      ts,
      ts,
    );
    insUsage.run("s-e2e-3", "turn-3a", projectId, "codex", "gpt-5.4", 50_000, 10_000, ts, ts);
  } finally {
    deskDb.close();
  }
}

test.describe("real af-desk-server per-run and per-task token usage E2E", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({ legacyFixture: true });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("renders live /api/usage/breakdown per-run, per-task, and null unpriced cost in ReportsPage", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const setupRes = await page.request.fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: authHeaders,
      data: {},
    });
    expect(setupRes.status()).toBeLessThan(300);

    const createRes = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      data: { name: "Usage E2E Repo", path: server.repo, defaultBranch: "main" },
    });
    expect(createRes.status(), await createRes.text()).toBe(201);
    const { project } = (await createRes.json()) as { project: { id: string; path: string } };

    seedUsageDatabases(server.home, project.id, project.path);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/reports`);

    const card = page.getByTestId("af-run-breakdown-card");
    await expect(card).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("tokens-per-completed-run")).toHaveText("200k");
    await expect(page.getByTestId("tokens-per-completed-task")).toHaveText("200k");

    const totalCost = page.getByTestId("af-run-total-cost");
    await expect(totalCost).toContainText(/Unpriced|미집계/);
    await expect(totalCost).not.toContainText("$0.00");

    const runRows = page.getByTestId("af-run-usage-row");
    await expect(runRows).toHaveCount(3);
    const liveRow = runRows.filter({ hasText: "run-e2e-live" });
    await expect(liveRow.getByText("Running", { exact: true })).toBeVisible();
    await expect(liveRow).not.toContainText("DONE");
    const unpricedRunRow = runRows.filter({ hasText: "run-e2e-unpriced" });
    await expect(unpricedRunRow).toContainText("Completed");
    await expect(unpricedRunRow).toContainText(/Unpriced|미집계/);
    await expect(unpricedRunRow).not.toContainText("$0.00");

    await card.getByRole("tab", { name: "By task" }).click();
    const taskRows = page.getByTestId("af-task-usage-row");
    await expect(taskRows).toHaveCount(3);
    await expect(taskRows.filter({ hasText: "run-e2e-done" })).toContainText("Completed");
    await expect(taskRows.filter({ hasText: "run-e2e-live" })).toContainText("In progress");
    const unpricedTaskRow = taskRows.filter({ hasText: "t-unpriced" });
    await expect(unpricedTaskRow).toContainText(/Unpriced|미집계/);
    await expect(unpricedTaskRow).not.toContainText("$0.00");

    expect(pageErrors).toEqual([]);
  });
});
