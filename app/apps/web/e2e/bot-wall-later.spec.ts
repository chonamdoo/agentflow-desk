import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { LOST_CONNECTION, startProxiedServer } from "./support/proxied-server";

test("Later leaves a paused bot run waiting, Stop cancels it and Finish completes it", async ({
  page,
}) => {
  const server = await startProxiedServer();
  const withDb = <T>(use: (db: DatabaseSync) => T): T => {
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      return use(db);
    } finally {
      db.close();
    }
  };
  const runState = (runId = "run-wall") =>
    withDb(
      (db) =>
        (
          db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get(runId) as {
            state: string;
          }
        ).state,
    );
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const created = await page.request.post(`${server.url}/api/bots`, {
      headers,
      data: { displayName: "Copy editor", slug: "copy-editor", role: "Edits posts" },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { bot } = (await created.json()) as { bot: { botId: string } };
    const pauseRun = (runId: string) =>
      withDb((db) =>
        db
          .prepare(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES (?, ?, 'custom', 'chain-wall', 'owner', 0, 2, 1, 'WAITING_HUMAN_WALL', 1000, ?, ?)",
          )
          .run(runId, bot.botId, Date.now(), Date.now()),
      );
    pauseRun("run-wall");

    const sent: string[] = [];
    page.on("request", (request) => {
      if (request.url().endsWith("/browser/wall/resolve")) sent.push(request.postData() ?? "");
    });
    const openBot = async () => {
      await page.goto(`${server.url}/bots`);
      await page.getByText("Copy editor").first().click();
      await expect(page.getByTestId("bot-browser-wall-card")).toBeVisible();
    };
    await page.goto(server.launchUrl);
    await openBot();
    await page.getByTestId("bot-browser-wall-later-btn").click();
    await expect(page.getByTestId("bot-browser-wall-later-note")).toBeVisible();
    await expect(page.getByTestId("bot-browser-wall-card")).toHaveCount(0);
    expect(sent).toEqual([]);
    expect(runState()).toBe("WAITING_HUMAN_WALL");

    await page.getByTestId("bot-browser-wall-later-note").click();
    await expect(page.getByTestId("bot-browser-wall-card")).toBeVisible();
    expect(sent).toEqual([]);

    await openBot();
    server.onPageRequest(/\/browser\/wall\/resolve$/, () => LOST_CONNECTION, { times: 1 });
    await page.getByTestId("bot-browser-wall-abort-btn").click();
    await expect(page.getByTestId("bot-browser-wall-error")).toBeVisible();
    await expect(page.getByTestId("bot-browser-wall-card")).toBeVisible();
    expect(runState()).toBe("WAITING_HUMAN_WALL");

    sent.length = 0;
    await page.getByTestId("bot-browser-wall-abort-btn").click();
    await expect(page.getByTestId("bot-browser-wall-card")).toHaveCount(0);
    await expect.poll(() => runState()).toBe("CANCELLED");
    expect(sent.map((body) => JSON.parse(body))).toEqual([{ action: "abort", runId: "run-wall" }]);

    pauseRun("run-stopped");
    await openBot();
    withDb((db) => db.exec("UPDATE bot_runs SET state = 'ESTOPPED' WHERE run_id = 'run-stopped'"));
    await page.getByTestId("bot-browser-wall-abort-btn").click();
    await expect(page.getByTestId("bot-browser-wall-card")).toHaveCount(0);
    expect(runState("run-stopped")).toBe("ESTOPPED");

    pauseRun("run-finish");
    await openBot();
    await page.getByTestId("bot-browser-wall-finish-btn").click();
    await expect(page.getByTestId("bot-browser-wall-card")).toHaveCount(0);
    await expect.poll(() => runState("run-finish")).toBe("DONE");
  } finally {
    await server.stop();
  }
});
