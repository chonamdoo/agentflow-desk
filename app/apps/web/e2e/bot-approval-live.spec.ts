import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("an approval shows and leaves while the bot is open without a reload", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    await post("/setup/complete", {});
    const { bot } = (await post("/bots", {
      displayName: "Copy editor",
      slug: "copy-editor",
      role: "Edits posts",
    })) as { bot: { botId: string } };
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      db.prepare(
        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-live', ?, 'custom', 'chain-live', 'owner', 0, 2, 1, 'RUNNING', 1000, ?, ?)",
      ).run(bot.botId, Date.now(), Date.now());
    } finally {
      db.close();
    }

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await page.getByText("Copy editor").first().click();
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    const ask = (stepId: string) =>
      post(`/bots/${encodeURIComponent(bot.botId)}/approvals`, {
        runId: "run-live",
        stepId,
        actionClass: "write_external",
      });
    const requests = page.getByTestId("bot-inline-approvals").getByRole("article");
    await expect(requests).toHaveCount(0);

    await ask("step-1");
    await expect(requests).toHaveCount(1);
    await expect(requests).toContainText("step-1");
    const { approvalId } = (await ask("step-2")) as { approvalId: string };
    await expect(requests).toHaveCount(2);

    await post(`/bots/approvals/${encodeURIComponent(approvalId)}/deny`, { reason: "not today" });
    await expect(requests).toHaveCount(1);
    await expect(requests).toContainText("step-1");
  } finally {
    await server.stop();
  }
});
