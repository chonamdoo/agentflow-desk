import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const evidence = (name: string) =>
  process.env.AF_EVIDENCE_DIR ? { path: join(process.env.AF_EVIDENCE_DIR, name) } : {};

let server: E2eServer;
let projectId = "";

async function api(page: Page, method: string, path: string, data?: unknown) {
  const response = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data,
  });
  expect(response.ok(), `${method} ${path} ${await response.text()}`).toBe(true);
  return response.json();
}

function writeRows(write: (db: DatabaseSync) => void) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    write(db);
  } finally {
    db.close();
  }
}

test.beforeAll(async ({ browser }) => {
  test.setTimeout(120_000);
  server = await startE2eServer({ legacyFixture: true });
  const page = await browser.newPage();
  await api(page, "POST", "/setup/complete", {});
  await api(page, "PATCH", "/settings", { appearance: { language: "en" } });
  const { project } = await api(page, "POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  projectId = project.id;
  await page.close();
  const now = new Date().toISOString();
  writeRows((db) => {
    const notice = db.prepare(
      "INSERT INTO inbox_items (id, kind, notify, status, title, project_id, created_at, updated_at) VALUES (?, 'message', 'needs_you', 'open', ?, ?, ?, ?)",
    );
    notice.run("n1", "First notice", projectId, now, now);
    notice.run("n2", "Second notice", projectId, now, now);
    db.prepare(
      "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) VALUES ('s1', ?, 'agent', '{\"kind\":\"user\"}', 's1', 's1', 'task:s1', ?, 'claude', 'auto', 'idle', ?, ?, ?)",
    ).run(projectId, JSON.stringify({ projectId, write: true, paths: [] }), server.repo, now, now);
    db.prepare(
      "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, model, role, source, input_tokens, output_tokens, reported_cost_usd, ts, updated_at) VALUES ('s1', 't1', 'th', ?, 'unseen-provider', 'unseen-model', 'agent', 'user', 1000, 200, 0.5, ?, ?)",
    ).run(projectId, now, now);
    const reasoning = db.prepare(
      "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, ts, updated_at) VALUES (?, 't1', 'th', ?, 'm', 'bot', 'user', ?, ?, ?, ?, ?, ?, ?)",
    );
    reasoning.run("bot:outside", "openai-responses", 10_000, 5_000, 20_000, 0, 3_000, now, now);
    reasoning.run("bot:inside", "codex", 4_000, 6_000, 0, 2_000, 2_000, now, now);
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

test("token totals match the server and their parts add up with reasoning inside or outside output", async ({
  page,
}) => {
  const { totals } = await api(page, "GET", "/usage/report");
  expect(totals.totalTokens).toBe(49_200);
  await page.goto(`${server.url}/usage`);
  await page.getByTestId("usage-overlay").getByRole("tab", { name: "Tokens" }).click();
  const panel = page.getByTestId("usage-tokens-panel");
  await expect(panel.locator("strong").first()).toHaveText("49k");
  await expect(panel.locator("dl").first().locator("dd")).toHaveText(["13k", "14k", "22k"]);
  await page.goto(`${server.url}/reports`);
  const tile = page.getByTestId("usage-tokens");
  await expect(tile).toContainText("49k");
  await expect(tile).toContainText("13k in · 14k out · 20k cached");
});
