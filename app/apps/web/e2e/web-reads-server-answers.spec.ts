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

test("the project page reads its status once instead of asking again and again", async ({
  page,
}) => {
  let asked = 0;
  page.on("request", (request) => {
    if (request.url().endsWith(`/api/orchestration/projects/${projectId}/status`)) asked += 1;
  });
  await page.goto(`${server.url}/projects/${projectId}?tab=work`);
  await expect.poll(() => asked).toBeGreaterThan(0);
  await page.waitForTimeout(8_000);
  expect(asked).toBe(1);
});

test("large text keeps the spend chart and budget inside the card", async ({ page }) => {
  const { settings } = await api(page, "GET", "/usage/settings");
  await api(page, "PUT", "/usage/settings", {
    ...settings,
    budgets: [
      { id: "b1", projectId, period: "daily", limitUsd: 1, warnAtPercent: 40, enabled: true },
    ],
  });
  await page.setViewportSize({ width: 320, height: 800 });
  await page.goto(`${server.url}/projects/${projectId}?tab=settings`);
  const card = page.getByTestId("project-spend");
  await expect(card).toContainText("$0.50 / $1.00");
  await page.addStyleTag({ content: "html{font-size:200% !important}" });
  const outside = () =>
    card.evaluate((node) => {
      const inner = node.getBoundingClientRect();
      return [...node.querySelectorAll("*")]
        .filter((child) => {
          const box = child.getBoundingClientRect();
          return box.width > 0 && (box.right > inner.right + 1 || box.left < inner.left - 1);
        })
        .map((child) => `${child.tagName} ${child.textContent}`);
    });
  await card.scrollIntoViewIfNeeded();
  await card.screenshot(evidence("spend-large-text.png"));
  await expect.poll(outside).toEqual([]);
});
