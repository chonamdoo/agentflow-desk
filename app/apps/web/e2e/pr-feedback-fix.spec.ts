import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import {
  api,
  createSession,
  measureMatrix,
  openProject,
  startWorkAssistServer,
  stopWorkAssistServer,
  type WorkAssistServer,
  waitForReply,
} from "./support/work-assist";

const ITEM = "work-assist-feedback-item";

async function seeded(page: Page, server: WorkAssistServer) {
  const projectId = await openProject(page, server);
  const sessionId = await createSession(page, server, projectId, "first change");
  await waitForReply(page, server, sessionId);
  seedPrFeedback(server, sessionId);
  return sessionId;
}

function fixRequests(page: Page) {
  const sent: string[] = [];
  page.on("request", (req) => {
    if (req.method() === "POST" && req.url().endsWith(`/api/inbox/${ITEM}/pr-feedback/fix`)) {
      sent.push(req.url());
    }
  });
  return sent;
}

test("the fix turn button follows the emergency stop and sends once", async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
  mkdirSync(evidenceDir, { recursive: true });
  const server = await startWorkAssistServer();
  try {
    const sessionId = await seeded(page, server);
    const fix = page.getByTestId("inbox-pr-feedback-fix");
    await measureMatrix(
      page,
      server,
      "pr-feedback-fix",
      async () => {
        await page.goto(`${server.url}/inbox`);
        await expect(fix).toBeEnabled();
        return fix.locator("xpath=ancestor::article[1]");
      },
      evidenceDir,
    );

    await api(page, server, "POST", "/bots/estop", { active: true });
    await expect(fix).toBeDisabled();
    await expect(page.getByText("긴급 정지 중이에요.", { exact: false }).first()).toBeVisible();
    await api(page, server, "POST", "/bots/estop", { active: false });
    await expect(fix).toBeEnabled();

    const turnCount = async () =>
      (await api(page, server, "GET", `/sessions/${sessionId}/snapshot`)).turns.length as number;
    const before = await turnCount();
    const sent = fixRequests(page);
    const answered = page.waitForResponse((res) => res.url().endsWith("/pr-feedback/fix"));
    await fix.evaluate((button: HTMLElement) => {
      button.click();
      button.click();
    });
    expect((await answered).status()).toBe(202);
    await expect.poll(turnCount).toBe(before + 1);
    await expect(fix).toHaveCount(0);
    expect(sent).toHaveLength(1);
  } finally {
    await stopWorkAssistServer(server);
  }
});

test("the fix turn button goes away when the server has the feature switched off", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startWorkAssistServer({ AFDESK_B_OFF: "1" });
  try {
    await seeded(page, server);
    const snapshot = await api(page, server, "GET", "/snapshot");
    const advertised = snapshot.capabilities.items["sessions.pr_feedback"]?.state;
    console.log(`[off] sessions.pr_feedback=${advertised}`);
    await page.goto(`${server.url}/inbox`);
    await expect(page.getByText("[PR #42]", { exact: false }).first()).toBeVisible();
    const fix = page.getByTestId("inbox-pr-feedback-fix");
    if (advertised === "available") {
      const answered = page.waitForResponse((res) => res.url().endsWith("/pr-feedback/fix"));
      await fix.click();
      expect((await answered).status()).toBe(503);
    }
    await expect(fix).toHaveCount(0);
  } finally {
    await stopWorkAssistServer(server);
  }
});

function seedPrFeedback(server: WorkAssistServer, sessionId: string) {
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const { project_id } = db
      .prepare("SELECT project_id FROM sessions WHERE id = ?")
      .get(sessionId) as { project_id: string };
    const now = new Date().toISOString();
    const pr = JSON.stringify({
      repository: "codeden-e2e/demo",
      number: 42,
      url: "https://github.com/codeden-e2e/demo/pull/42",
      state: "open",
      title: "Fix widget",
      headSha: "a".repeat(40),
    });
    db.prepare(
      "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, pr, attempts, created_at, updated_at) VALUES (?, 'pr_review', 'open', 'normal', 'needs_you', ?, ?, ?, ?, ?, 1, ?, ?)",
    ).run(
      ITEM,
      "[PR #42] 체크 실패: Fix widget",
      "실패한 체크: ci/test",
      project_id,
      sessionId,
      pr,
      now,
      now,
    );
    db.prepare(
      "INSERT INTO session_pr_links (session_id, repository, pr_number, created_at) VALUES (?, 'codeden-e2e/demo', 42, ?)",
    ).run(sessionId, now);
    db.prepare(
      "INSERT INTO session_pr_feedback_deliveries (session_id, repository, pr_number, head_sha, inbox_item_id, category, summary_json, created_at, updated_at) VALUES (?, 'codeden-e2e/demo', 42, ?, ?, 'ci_failure', ?, ?, ?)",
    ).run(
      sessionId,
      "a".repeat(40),
      ITEM,
      JSON.stringify({ failingChecks: ["ci/test"] }),
      now,
      now,
    );
  } finally {
    db.close();
  }
}
