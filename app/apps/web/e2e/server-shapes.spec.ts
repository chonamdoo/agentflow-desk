import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import { type E2eServer, startE2eServer } from "./support/server";

const evidence = (name: string) =>
  process.env.AF_EVIDENCE_DIR ? { path: join(process.env.AF_EVIDENCE_DIR, name) } : {};

function seed(server: E2eServer, write: (db: DatabaseSync) => void) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    write(db);
  } finally {
    db.close();
  }
}

function caller(server: E2eServer, page: Page) {
  const headers = { authorization: `Bearer ${server.token}` };
  return async (method: string, path: string, data?: unknown) => {
    const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
    expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
    return res.json();
  };
}

test("the factory digest button shows what the server counted, and it stays", async ({ page }) => {
  const server = await startFactoryServer();
  try {
    const { id } = await openFactoryProject(server, page);
    const api = caller(server, page);
    await api("PUT", `/projects/${id}/vision`, { vision: "# Vision\n- Ship small\n" });
    await api("PUT", `/projects/${id}/autonomy`, {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 25 },
    });
    seed(server, (db) => {
      const add = db.prepare(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
      );
      const now = new Date().toISOString();
      for (const [key, stage] of [
        ["a", "merged"],
        ["b", "merged"],
        ["c", "rejected"],
      ] as const) {
        add.run(`item-${key}`, id, stage, `issue:${key}`, JSON.stringify({ title: key }), now, now);
      }
    });
    await page.goto(`${server.url}/projects/${id}?tab=work`);
    const panel = page.getByTestId("factory-panel");
    await panel.getByRole("button", { name: "Digest", exact: true }).click();
    await expect(page.getByText("2 shipped, 1 rejected, 0 waiting").first()).toBeVisible();
    const last = page.getByTestId("factory-last-digest");
    await expect(last).toContainText("2 shipped, 1 rejected, 0 waiting");
    await expect(last).not.toContainText("$");
    await panel.screenshot(evidence("digest.png"));
    await page.reload();
    await expect(last).toContainText("2 shipped, 1 rejected, 0 waiting");
  } finally {
    await server.stop();
  }
});

test("the project spend card shows the server's costs and never a made-up zero", async ({
  page,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  try {
    const api = caller(server, page);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}?tab=settings`);
    const card = page.getByTestId("project-spend");
    await expect(card).toContainText("오늘—7일—이번 달—");
    await expect(card).not.toContainText("$");

    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      title: "Spend",
      purpose: "build",
    });
    const now = new Date().toISOString();
    const spend = (turn: string, provider: string, model: string, usd: number | null) =>
      seed(server, (db) => {
        db.prepare(
          "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at) VALUES (?, ?, 'th', ?, ?, NULL, ?, 'agent', 'user', 100, 10, 0, 0, 0, ?, ?, ?)",
        ).run(sessionId, turn, project.id, provider, model, usd, now, now);
      });
    spend("t1", "never-seen", "mystery-model", null);
    await page.reload();
    await expect(card).toContainText("오늘미집계7일미집계이번 달미집계");
    await expect(card).not.toContainText("$");
    await card.screenshot(evidence("spend-unknown.png"));

    spend("t2", "claude", "claude-opus-5-6", 3.2);
    await page.reload();
    await expect(card).toContainText("오늘일부 $3.20");
    await expect(card).toContainText("주로 claude-opus-5-6");
    await card.screenshot(evidence("spend-partial.png"));
  } finally {
    await server.stop();
  }
});

test("bots only say they work or wait when the server says so", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const api = caller(server, page);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const members = ["alpha-bot", "beta-bot"];
    for (const id of members) {
      await api("POST", "/bots", { botId: id, slug: id, displayName: id, role: "writer" });
    }
    await api("POST", "/bots/rooms", {
      roomId: "shape-room",
      name: "모양 확인",
      mode: "coordinator",
      coordinatorBotId: members[0],
      members,
    });
    const turn = (state: string, owner: string | null) =>
      seed(server, (db) => {
        db.prepare("UPDATE p4_rooms SET state = ?, turn_owner = ? WHERE room_id = ?").run(
          state,
          owner,
          "shape-room",
        );
      });
    const row = (id: string) =>
      page.getByTestId("sidebar-bots-section").locator(`a[href="/bots/${id}"]`);
    const working = page.getByTestId("room-working-panel");
    turn("ROUTING", null);
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots?room=shape-room`);
    await expect(page.getByTestId("room-thread-view")).toContainText("모양 확인");
    await expect(row("alpha-bot")).toBeVisible();
    await expect(row("alpha-bot")).not.toContainText("작업 중");
    await expect(working).toHaveCount(0);
    await page.screenshot(evidence("room-unknown.png"));

    turn("TURN_ACTIVE", "beta-bot");
    await page.reload();
    await expect(working).toContainText("1명이 답하는 중");
    await expect(row("beta-bot")).toContainText("작업 중");
    await expect(row("alpha-bot")).not.toContainText("작업 중");
    await page.screenshot(evidence("room-beta.png"));

    turn("IDLE", null);
    seed(server, (db) => {
      db.prepare(
        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-shape', 'alpha-bot', 'custom', 'chain-shape', 'owner', 0, 2, 1, 'RUNNING', 1000, ?, ?)",
      ).run(Date.now(), Date.now());
    });
    await page.reload();
    await expect(row("alpha-bot")).toBeVisible();
    await expect(row("alpha-bot")).not.toContainText("확인");
    const { approvalId } = await api("POST", "/bots/alpha-bot/approvals", {
      runId: "run-shape",
      stepId: "step-1",
      actionClass: "write_external",
    });
    await expect(row("alpha-bot")).toContainText("확인");
    await expect(row("beta-bot")).not.toContainText("확인");
    await page.getByTestId("sidebar-bots-section").screenshot(evidence("sidebar-needs.png"));
    await api("POST", `/bots/approvals/${approvalId}/deny`, { reason: "not now" });
    await expect(row("alpha-bot")).not.toContainText("확인");
  } finally {
    await server.stop();
  }
});

test("a workflow run and an account made elsewhere arrive without a reload", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const api = caller(server, page);
    await api("POST", "/setup/complete", {});
    await api("POST", "/bots", {
      botId: "flow-bot",
      slug: "flow-bot",
      displayName: "flow-bot",
      role: "writer",
    });
    await api("POST", "/bots/flow-bot/workflows", {
      workflowId: "wf_shape",
      name: "Shape",
      steps: [
        {
          kind: "ask_owner",
          stepName: "Ask",
          question: "Ready?",
          inputStateKeys: [],
          outputKey: "answer",
        },
      ],
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/flow-bot`);
    await page.getByTestId("toggle-inspector-btn").click();
    await page.getByTestId("inspector-disclosure-workflows").locator("summary").click();
    await expect(page.getByTestId("workflow-card-wf_shape")).toBeVisible();
    const rows = page.locator('[data-testid^="workflow-run-row-"]');
    await expect(rows).toHaveCount(0);
    await api("POST", "/bots/flow-bot/workflows/wf_shape/run", {});
    await expect(rows).toHaveCount(1);

    await page.goto(`${server.url}/settings/providers`);
    const accounts = page.getByTestId("provider-accounts-section");
    await expect(accounts).toBeVisible();
    await expect(accounts).not.toContainText("added-elsewhere");
    await api("POST", "/provider-accounts", {
      id: "added-elsewhere",
      label: "added-elsewhere",
      providerKind: "claude",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: "profiles/added-elsewhere",
      enabled: true,
    });
    await expect(accounts).toContainText("added-elsewhere");
  } finally {
    await server.stop();
  }
});
