import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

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
    insUsage.run(
      "s-e2e-3",
      "turn-3b",
      projectId,
      "claude",
      "claude-sonnet-4",
      40_000,
      10_000,
      ts,
      ts,
    );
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
    await page.waitForURL((url) => !url.searchParams.has("token"));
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

    await page
      .getByRole("tablist", { name: "Break down by" })
      .getByRole("tab", { name: "Provider" })
      .click();
    await page
      .getByRole("tablist", { name: "Measure" })
      .getByRole("tab", { name: "Tokens" })
      .click();
    const claudeBar = page
      .locator('[data-testid="chart-bar-segment"][data-series="claude"]')
      .first();
    const codexBar = page.locator('[data-testid="chart-bar-segment"][data-series="codex"]').first();
    const agyBar = page.locator('[data-testid="chart-bar-segment"][data-series="agy"]').first();
    await expect(claudeBar).toBeVisible();
    await expect(codexBar).toBeVisible();
    await expect(agyBar).toBeVisible();
    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    const neutrals = new Set(["rgb(163, 162, 156)", "rgb(107, 106, 101)"]);
    for (const theme of ["light", "dark"] as const) {
      await page.request.fetch(`${server.url}/api/settings`, {
        method: "PATCH",
        headers: authHeaders,
        data: { appearance: { theme } },
      });
      await page.evaluate((mode) => {
        localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference: mode }, version: 0 }),
        );
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.style.colorScheme = mode;
        document.documentElement.dataset.theme = mode;
      }, theme);
      await page.waitForTimeout(250);
      const isDark = await page.evaluate(() => document.documentElement.classList.contains("dark"));
      expect(isDark, `${theme} root dark class`).toBe(theme === "dark");
      const colors = await Promise.all([
        claudeBar.evaluate((el) => getComputedStyle(el).backgroundColor),
        codexBar.evaluate((el) => getComputedStyle(el).backgroundColor),
        agyBar.evaluate((el) => getComputedStyle(el).backgroundColor),
      ]);
      expect(new Set(colors).size, `${theme} provider colors must differ`).toBe(3);
      for (const color of colors) {
        expect(neutrals.has(color), `${theme} unexpected neutral ${color}`).toBe(false);
      }
      for (const width of [320, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - window.innerWidth,
        );
        expect(overflow, `${theme} ${width}px overflow`).toBeLessThanOrEqual(1);
        if (evidenceDir) {
          mkdirSync(evidenceDir, { recursive: true });
          await page.locator('[data-testid="daily-chart"]').scrollIntoViewIfNeeded();
          await page.screenshot({
            path: join(evidenceDir, `reports-provider-${theme}-${width}.png`),
          });
        }
      }
    }

    expect(pageErrors).toEqual([]);
  });
});

async function apiJson<T>(
  srv: E2eServer,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await fetch(`${srv.url}/api${path}`, {
    method,
    headers: {
      authorization: `Bearer ${srv.token}`,
      "content-type": "application/json",
    },
    ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
  });
  const text = await res.text();
  expect(res.status, `${method} ${path}: ${text}`).toBeLessThan(300);
  return JSON.parse(text) as T;
}

test.describe("live usage and archived PR badge", () => {
  let liveServer: E2eServer;
  let projectId = "";
  let liveSessionId = "";

  test.beforeAll(async () => {
    test.setTimeout(150_000);
    liveServer = await startE2eServer({
      env: (base, env) => {
        const bin = join(base, "usage-live-provider");
        const okResult = JSON.stringify({
          type: "result",
          subtype: "success",
          session_id: "usage-live-session",
          result: "OK",
          usage: { input_tokens: 1000, output_tokens: 200 },
          modelUsage: {
            [discoveredModel]: { inputTokens: 1000, outputTokens: 200, contextWindow: 200_000 },
          },
        });
        const failResult = JSON.stringify({
          type: "result",
          is_error: true,
          session_id: "usage-live-session",
          result: "Turn failed intentionally",
          usage: { input_tokens: 2000, output_tokens: 300 },
          modelUsage: {
            [discoveredModel]: { inputTokens: 2000, outputTokens: 300, contextWindow: 200_000 },
          },
        });
        writeFileSync(
          bin,
          `#!/bin/sh
case "$*" in
  *"[FAIL_TURN]"*) printf '%s\\n' '${failResult}' ;;
  *) printf '%s\\n' '${okResult}' ;;
esac
`,
          { mode: 0o755 },
        );
        return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
      },
    });
    await apiJson(liveServer, "POST", "/setup/complete", {});
    await apiJson(liveServer, "PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await apiJson<{ project: { id: string } }>(
      liveServer,
      "POST",
      "/projects",
      {
        name: "live usage repo",
        kind: "github",
        github: {
          owner: "acme",
          repo: "demo",
          remoteUrl: "https://github.com/acme/demo.git",
          defaultBranch: "main",
        },
        path: liveServer.repo,
      },
    );
    projectId = project.id;
    const created = await apiJson<{ session: { id: string } }>(liveServer, "POST", "/sessions", {
      projectId,
      role: "agent",
      provider: "claude",
      model: discoveredModel,
      purpose: "live usage",
      workKey: "usage:live",
    });
    liveSessionId = created.session.id;
  });

  test.afterAll(async () => {
    await liveServer?.stop();
  });

  test("open /reports refreshes after turn.completed", async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width: 1280, height: 720 });
    await page.goto(liveServer.launchUrl);
    await page.goto(`${liveServer.url}/reports`);
    await expect(page.getByTestId("reports-page")).toBeVisible();
    const todayLink = page.getByTestId("statusbar-today");
    await expect(todayLink).toHaveAttribute("data-state", "ready");
    const tokens = page.getByTestId("usage-tokens");
    const beforeTokens = (await tokens.textContent()) ?? "";
    const beforeToday = (await todayLink.textContent()) ?? "";

    await api(liveServer, page, "POST", `/sessions/${encodeURIComponent(liveSessionId)}/messages`, {
      text: "complete turn",
    });
    await expect.soft(tokens).not.toHaveText(beforeTokens, { timeout: 30_000 });
    await expect.soft(todayLink).not.toHaveText(beforeToday, { timeout: 30_000 });
  });

  test("today usage refreshes after agent.turn.failed", async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width: 1280, height: 720 });
    await page.goto(liveServer.launchUrl);
    await page.goto(`${liveServer.url}/reports`);
    await expect(page.getByTestId("reports-page")).toBeVisible();
    const todayLink = page.getByTestId("statusbar-today");
    await expect(todayLink).toHaveAttribute("data-state", "ready");
    const tokens = page.getByTestId("usage-tokens");
    const beforeToday = (await todayLink.textContent()) ?? "";
    const beforeTokens = (await tokens.textContent()) ?? "";

    await api(liveServer, page, "POST", `/sessions/${encodeURIComponent(liveSessionId)}/messages`, {
      text: "[FAIL_TURN] fail turn",
    });
    await expect.soft(todayLink).not.toHaveText(beforeToday, { timeout: 30_000 });
    await expect.soft(tokens).not.toHaveText(beforeTokens, { timeout: 30_000 });
  });

  test("archived session fetches PR checks once", async ({ page }) => {
    test.setTimeout(90_000);
    await page.goto(liveServer.launchUrl);
    const archivedCreated = await api<{ session: { id: string } }>(
      liveServer,
      page,
      "POST",
      "/sessions",
      {
        projectId,
        role: "agent",
        provider: "claude",
        model: discoveredModel,
        purpose: "archived pr",
        workKey: "usage:archived",
      },
    );
    const archivedId = archivedCreated.session.id;
    const now = new Date().toISOString();
    withDb(liveServer.home, (db) => {
      db.prepare(
        `INSERT INTO github_prs (
          project_id, number, title, state, url, head_branch, base_branch, head_sha, checks,
          session_id, author, review_decision, reviews, mergeable, linked_issues,
          requested_reviewers, commits, created_at, updated_at, merged_at, closed_at, synced_at
        ) VALUES (?, 42, 'Archived PR', 'open', 'https://github.com/acme/demo/pull/42', 'feat/archived', 'main', 'abcdef1', ?, ?, 'octo', 'none', '[]', 'mergeable', '[]', '[]', '[]', ?, ?, NULL, NULL, ?)`,
      ).run(
        projectId,
        JSON.stringify([{ name: "ci", status: "completed", conclusion: "success" }]),
        archivedId,
        now,
        now,
        now,
      );
    });
    await api(liveServer, page, "POST", `/sessions/${encodeURIComponent(archivedId)}/archive`, {});

    let githubRequests = 0;
    page.on("request", (req) => {
      if (new URL(req.url()).pathname === `/api/sessions/${archivedId}/github`) {
        githubRequests += 1;
      }
    });

    await page.setViewportSize({ width: 1600, height: 900 });
    await page.evaluate(() =>
      localStorage.setItem(
        "codeden.layout",
        JSON.stringify({ state: { rightOpen: false }, version: 0 }),
      ),
    );
    await page.goto(`${liveServer.url}/sessions/${archivedId}`);
    await expect(
      page.getByTestId("session-github-badges").locator('[data-checks="success"]'),
    ).toBeVisible({ timeout: 30_000 });
    expect(githubRequests).toBe(1);
  });
});
