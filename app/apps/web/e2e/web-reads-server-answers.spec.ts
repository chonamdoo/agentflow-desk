import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import { type E2eServer, startE2eServer } from "./support/server";

const evidence = (name: string) =>
  process.env.AF_EVIDENCE_DIR ? { path: join(process.env.AF_EVIDENCE_DIR, name) } : {};

function apiOf(server: E2eServer, page: Page) {
  return async (method: string, path: string, data?: unknown) => {
    const response = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    expect(response.ok(), `${method} ${path} ${await response.text()}`).toBe(true);
    return response.json();
  };
}

function writeRows(server: E2eServer, write: (db: DatabaseSync) => void) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    write(db);
  } finally {
    db.close();
  }
}

function noon(daysAgo: number): Date {
  const at = new Date();
  at.setHours(12, 0, 0, 0);
  at.setDate(at.getDate() - daysAgo);
  return at;
}

test.describe("inbox, spend and digest", () => {
  let server: E2eServer;
  let project: { id: string };

  test.beforeAll(async ({ browser }) => {
    test.setTimeout(120_000);
    server = await startFactoryServer();
    const page = await browser.newPage();
    project = await openFactoryProject(server, page);
    await page.close();
    const now = noon(0).toISOString();
    writeRows(server, (db) => {
      db.prepare(
        "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES ('s1', ?, 'agent', '{\"kind\":\"user\"}', 's1', 's1', 'task:s1', ?, 'claude', 'auto', 'idle', ?, ?, ?)",
      ).run(
        project.id,
        JSON.stringify({ projectId: project.id, write: true, paths: [] }),
        server.repo,
        now,
        now,
      );
      const notice = db.prepare(
        "INSERT INTO inbox_items (id, kind, notify, status, title, project_id, created_at, updated_at) VALUES (?, 'message', 'needs_you', 'open', ?, ?, ?, ?)",
      );
      notice.run("n1", "First notice", project.id, now, now);
      notice.run("n2", "Second notice", project.id, now, now);
      const item = db.prepare(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at, rev) VALUES (?, ?, ?, ?, ?, ?, ?, 1)",
      );
      for (const [id, stage] of [
        ["i1", "merged"],
        ["i2", "rejected"],
        ["i3", "building"],
      ] as const)
        item.run(id, project.id, stage, `task:${id}`, JSON.stringify({ title: id }), now, now);
    });
  });

  test.beforeEach(async ({ page }) => {
    await page.goto(server.launchUrl);
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("dismissing notices tells how many went, and undo brings them back", async ({ page }) => {
    await page.goto(`${server.url}/inbox`);
    await expect(page.getByText("First notice").first()).toBeVisible();
    await page.getByRole("button", { name: "Dismiss 2", exact: true }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Dismiss 2" }).click();
    await expect(page.getByText("Dismissed 2 notices", { exact: true })).toBeVisible();
    await expect(page.getByText("You're all caught up", { exact: true })).toBeVisible();
    await page.screenshot(evidence("inbox-dismissed.png"));
    await page.getByRole("button", { name: "Undo", exact: true }).click();
    await expect(page.getByText("Restored 2 notices", { exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Dismiss 2", exact: true })).toBeVisible();
  });

  test("project spend shows an unknown cost as unknown, never as zero", async ({ page }) => {
    const api = apiOf(server, page);
    const turn = (id: string, daysAgo: number, model: string, cost: number | null) =>
      writeRows(server, (db) => {
        const at = noon(daysAgo).toISOString();
        db.prepare(
          "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, model, role, source, input_tokens, output_tokens, reported_cost_usd, ts, updated_at) VALUES ('s1', ?, 'th', ?, 'unseen-provider', ?, 'agent', 'user', 1000, 200, ?, ?, ?)",
        ).run(id, project.id, model, cost, at, at);
      });
    const card = page.getByTestId("project-spend");
    const cost = (label: string) => card.locator("[data-cost-status]").filter({ hasText: label });
    turn("t1", 0, "unseen-model", null);
    await page.goto(`${server.url}/projects/${project.id}?tab=settings`);
    await expect(cost("Today")).toHaveText("TodayUnpriced");
    await expect(cost("7 days")).toHaveText("7 daysUnpriced");
    await expect(card).not.toContainText("$0.00");
    await card.screenshot(evidence("spend-unknown.png"));

    turn("t2", 0, "priced-model", 0.5);
    turn("t3", 3, "priced-model", 2);
    turn("t4", 10, "other-model", 4);
    turn("t5", 5, "unseen-model", null);
    const { settings } = await api("GET", "/usage/settings");
    await api("PUT", "/usage/settings", {
      ...settings,
      budgets: [
        {
          id: "b1",
          projectId: project.id,
          period: "daily",
          limitUsd: 1,
          warnAtPercent: 40,
          enabled: true,
        },
        {
          id: "b2",
          projectId: null,
          period: "daily",
          limitUsd: 777,
          warnAtPercent: 80,
          enabled: true,
        },
      ],
    });
    await page.reload();
    await expect(cost("Today")).toHaveText("TodayPartial $0.50");
    await expect(cost("7 days")).toHaveText("7 daysPartial $2.50");
    const chart = card.getByRole("img", { name: "Daily spend over the last 14 days" });
    await expect(chart.locator("i")).toHaveCount(4);
    await expect(chart.locator('i[title$="$4.00"]')).toHaveCount(1);
    await expect(chart.locator('i[data-cost-status="unknown"]')).toHaveCount(1);
    await expect(card).toContainText("Partial $0.50 / $1.00");
    await expect(card).not.toContainText("$777");
    await card.screenshot(evidence("spend-partial.png"));
  });

  test("a digest shows its counts and stays on the page", async ({ page }) => {
    const api = apiOf(server, page);
    await api("PUT", `/projects/${project.id}/vision`, { vision: "# Vision\n- Ship small\n" });
    await api("PUT", `/projects/${project.id}/autonomy`, {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 25 },
    });
    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    const panel = page.getByTestId("factory-panel");
    await panel.getByRole("button", { name: "Digest", exact: true }).click();
    await expect(page.getByText("Digest ready", { exact: true })).toBeVisible();
    await expect(page.getByText("1 shipped, 1 rejected, 1 waiting", { exact: true })).toBeVisible();
    const digest = panel.locator("details", { hasText: /^Digest \d{4}/ });
    await expect(digest).toContainText("1 shipped, 1 rejected, 1 waiting");
    await expect(digest).not.toContainText("$");
    await digest.scrollIntoViewIfNeeded();
    await page.screenshot(evidence("digest.png"));
  });
});

test.describe("bots, rooms, workflows and models", () => {
  let server: E2eServer;
  let base = "";
  let environment: NodeJS.ProcessEnv = {};
  let gate = "";

  test.beforeAll(async ({ browser }) => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (dir, env) => {
        base = dir;
        environment = env;
        gate = join(dir, "answer-now");
        mkdirSync(join(dir, "af-bin"), { recursive: true });
        const script = join(dir, "answer.mjs");
        writeFileSync(
          script,
          `import { existsSync, readFileSync } from "node:fs";
  readFileSync(0, "utf8");
  while (!existsSync(${JSON.stringify(gate)})) await new Promise((r) => setTimeout(r, 50));
  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "s", result: "Answered.", usage: { input_tokens: 12, output_tokens: 2 } }) + "\\n");
  `,
        );
        const bin = join(dir, "af-bin", "held-provider");
        writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
          mode: 0o755,
        });
        return { ...withClaudeDiscovery(dir, env, "First name"), AFDESK_TEST_PROVIDER_BIN: bin };
      },
    });
    const page = await browser.newPage();
    const api = apiOf(server, page);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      appearance: { language: "ko" },
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    for (const botId of ["alpha", "beta"])
      await api("POST", "/bots", {
        botId,
        slug: botId,
        displayName: botId,
        role: "writer",
        agentHarness: "claude",
        model: discoveredModel,
      });
    writeRows(server, (db) => {
      const now = Date.now();
      db.prepare(
        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-ask', 'beta', 'custom', 'chain-ask', 'owner', 0, 2, 1, 'WAITING_APPROVAL', 1000, ?, ?)",
      ).run(now, now);
      db.prepare(
        "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at) VALUES ('ask-1', 'beta', 'run-ask', 'act-1', 'write_scoped', ?, 1, 'pending', ?, ?)",
      ).run("a".repeat(64), now, now + 3_600_000);
    });
    await page.close();
  });

  test.beforeEach(async ({ page }) => {
    await page.goto(server.launchUrl);
  });

  test.afterAll(async () => {
    writeFileSync(gate, "");
    await server?.stop();
  });

  test("the sidebar marks only the bot that asks", async ({ page }) => {
    const sidebar = page.getByTestId("app-sidebar");
    await expect(sidebar.locator('a[href="/bots/beta"]')).toContainText("확인");
    await expect(sidebar.locator('a[href="/bots/alpha"]')).toHaveText("alpha");
    await sidebar.screenshot(evidence("sidebar-bots.png"));
  });

  test("a model list read again elsewhere appears without a reload", async ({ page }) => {
    const api = apiOf(server, page);
    await page.goto(`${server.url}/settings/providers`);
    const listed = page.getByTestId("model-visibility-claude");
    await expect(listed.getByText("First name", { exact: true })).toBeVisible();
    withClaudeDiscovery(base, environment, "Second name");
    await api("POST", "/providers/claude/refresh-models", {});
    await expect(listed.getByText("Second name", { exact: true })).toBeVisible();
  });

  test("a workflow started elsewhere appears in the open list", async ({ page }) => {
    const api = apiOf(server, page);
    const { workflow } = await api("POST", "/bots/alpha/workflows", {
      name: "Nightly check",
      steps: [
        {
          stepId: "s1",
          stepName: "Check",
          kind: "check",
          predicate: { stateKey: "ready", op: "equals", expected: true },
        },
      ],
    });
    await page.goto(`${server.url}/bots/alpha`);
    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await panel.locator("summary").click();
    await expect(panel).toContainText("Nightly check");
    const runs = panel.locator('[data-testid^="workflow-run-row-"]');
    await expect(runs).toHaveCount(0);
    await api("POST", `/bots/alpha/workflows/${workflow.workflowId}/run`, {});
    await expect(runs.first()).toBeVisible();
    await panel.screenshot(evidence("workflow-run.png"));
  });

  test("the room names the bot that is really answering", async ({ page }) => {
    const api = apiOf(server, page);
    await api("POST", "/bots/rooms", {
      roomId: "launch",
      name: "launch",
      mode: "coordinator",
      coordinatorBotId: "alpha",
      members: ["alpha", "beta"],
    });
    await page.goto(`${server.url}/bots?room=launch`);
    const input = page.getByTestId("room-composer-input");
    await input.fill("@beta 정리해 줘.");
    await input.press("Enter");
    const beta = page.getByTestId("working-room-item-beta");
    const alpha = page.getByTestId("working-room-item-alpha");
    await expect(beta).toHaveAttribute("data-status", "running");
    await expect(alpha).toHaveAttribute("data-status", "waiting");
    await expect(page.getByTestId("room-working-panel")).toContainText("1명이 답하는 중");
    await page.screenshot(evidence("room-answering.png"));
    writeFileSync(gate, "");
    await expect(page.getByTestId("room-working-panel")).toHaveCount(0);
  });
});
