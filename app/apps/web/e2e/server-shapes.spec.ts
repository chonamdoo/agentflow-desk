import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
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
