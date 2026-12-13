import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

async function openSessionDetails(page: Page): Promise<void> {
  const reading = page.getByTestId("context-window-reading");
  if (await reading.isVisible().catch(() => false)) return;
  const moreBtn = page
    .locator('button[aria-label="More"], button[aria-label="더 보기"]')
    .first();
  await expect(moreBtn).toBeVisible({ timeout: 15_000 });
  await moreBtn.click();
  const detailsItem = page
    .locator('[role="menuitem"]', { hasText: /Session details|세션 상세|대화 상세/i })
    .first();
  await expect(detailsItem).toBeVisible({ timeout: 5_000 });
  await detailsItem.click();
  await expect(reading).toBeVisible({ timeout: 15_000 });
}

function seedObservedTurnUsage(
  homeDir: string,
  row: {
    sessionId: string;
    turnId: string;
    projectId: string;
    model: string;
    inputTokens: number;
    outputTokens: number;
    lastContextTokens: number;
  },
): void {
  const ts = new Date().toISOString();
  const deskDb = new DatabaseSync(join(homeDir, "agentflow.db"));
  try {
    deskDb
      .prepare(`
        INSERT INTO usage_ledger (
          session_id, turn_id, thread_id, project_id, provider, account_id, model,
          role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
          reasoning_tokens, reported_cost_usd, ts, updated_at, last_context_tokens, tokens_observed
        )
        VALUES (?, ?, 'th-1', ?, 'claude', NULL, ?, 'agent', 'user', ?, ?, 0, 0, 0, 0, ?, ?, ?, 1)
      `)
      .run(
        row.sessionId,
        row.turnId,
        row.projectId,
        row.model,
        row.inputTokens,
        row.outputTokens,
        ts,
        ts,
        row.lastContextTokens,
      );
  } finally {
    deskDb.close();
  }
}

test.describe("real af-desk-server C37/C58 session usage unknown vs observed 0 vs positive E2E", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer();
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("distinguishes unknown, observed 0, and observed positive usage from live GET /api/usage/sessions/:id", async ({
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

    const projectRes = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      data: { name: "C37 Usage E2E", path: server.repo, defaultBranch: "main" },
    });
    expect(projectRes.status(), await projectRes.text()).toBe(201);
    const { project } = (await projectRes.json()) as { project: { id: string } };

    const createSession = async (purpose: string, model: string): Promise<string> => {
      const res = await page.request.fetch(`${server.url}/api/sessions`, {
        method: "POST",
        headers: authHeaders,
        data: {
          projectId: project.id,
          provider: "claude",
          model,
          purpose,
          role: "agent",
          workKey: `c37:${purpose.replace(/\s+/g, "-")}`,
          scope: { kind: "write" },
          autonomy: "standard",
        },
      });
      expect(res.status(), await res.text()).toBe(201);
      const payload = (await res.json()) as { session: { id: string } };
      return payload.session.id;
    };

    const unknownId = await createSession("usage-unknown", "claude-sonnet-4-6");
    const zeroId = await createSession("usage-zero", "claude-sonnet-4-6");
    const positiveId = await createSession("usage-positive", "claude-opus-4-6");

    seedObservedTurnUsage(server.home, {
      sessionId: zeroId,
      turnId: "t-zero-1",
      projectId: project.id,
      model: "claude-sonnet-4-6",
      inputTokens: 0,
      outputTokens: 0,
      lastContextTokens: 0,
    });
    seedObservedTurnUsage(server.home, {
      sessionId: positiveId,
      turnId: "t-pos-1",
      projectId: project.id,
      model: "claude-opus-4-6",
      inputTokens: 140_000,
      outputTokens: 10_000,
      lastContextTokens: 150_000,
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);

    await page.goto(`${server.url}/sessions/${unknownId}`);
    await openSessionDetails(page);
    const unknownReading = page.getByTestId("context-window-reading");
    await expect(unknownReading).toHaveText("— / 200K tokens");
    await expect(unknownReading).toHaveAttribute("data-usage-status", "unknown");
    await expect(page.getByText("No usage yet")).toBeVisible();
    await expect(page.getByTestId("session-cost")).toHaveCount(0);

    await page.goto(`${server.url}/sessions/${zeroId}`);
    await openSessionDetails(page);
    const zeroReading = page.getByTestId("context-window-reading");
    await expect(zeroReading).toHaveText("0 / 200K tokens · 0%");
    await expect(zeroReading).toHaveAttribute("data-usage-status", "observed");
    await expect(page.getByTestId("details-cost")).toContainText("$0.00");
    await expect(page.getByTestId("session-cost")).toContainText("0 tok");

    await page.goto(`${server.url}/sessions/${positiveId}`);
    await openSessionDetails(page);
    const positiveReading = page.getByTestId("context-window-reading");
    await expect(positiveReading).toHaveText("150K / 200K tokens · 75%");
    await expect(positiveReading).toHaveAttribute("data-usage-status", "observed");
    await expect(page.getByTestId("details-cost")).toBeVisible();
    await expect(page.getByTestId("session-cost")).toContainText("150k tok");

    expect(pageErrors).toEqual([]);
  });
});
