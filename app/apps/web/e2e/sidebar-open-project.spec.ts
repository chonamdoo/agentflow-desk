import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("only the open project is expanded and every shell shows the same waiting count", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: unknown) => {
      const response = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    await post("/setup/complete", {});
    const add = async (name: string): Promise<string> => {
      const path = join(server.userHome, name);
      mkdirSync(path);
      return (await post("/projects", { source: { type: "local", path } })).project.id;
    };
    const busy = await add("busy-shop");
    const quiet = await add("quiet-shop");
    const created = await post("/sessions", {
      projectId: busy,
      role: "agent",
      provider: "claude",
      purpose: "Fix checkout",
      workKey: "task:open-project",
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${quiet}/new`);
    const sidebar = page.getByTestId("app-sidebar");
    const toggle = (id: string) => sidebar.getByTestId(`sidebar-project-toggle-${id}`);
    await expect(toggle(quiet)).toHaveAttribute("aria-expanded", "true");
    await expect(sidebar.getByTestId(`sidebar-project-empty-${quiet}`)).toHaveText(
      /^(최근 대화 없음|No recent conversations)$/,
    );
    await expect(toggle(busy)).toHaveAttribute("aria-expanded", "false");
    await expect(sidebar.getByTestId("sidebar-inbox-total-badge")).toHaveCount(0);

    await page.goto(`${server.url}/sessions/${created.sessionId}`);
    await expect(toggle(busy)).toHaveAttribute("aria-expanded", "true");
    await expect(sidebar.getByTestId(`sidebar-project-tasks-${busy}`)).toContainText(
      "Fix checkout",
    );
    await expect(toggle(quiet)).toHaveAttribute("aria-expanded", "false");

    await toggle(quiet).click();
    await page.reload();
    await expect(toggle(quiet)).toHaveAttribute("aria-expanded", "true");

    const { bot } = await post("/bots", {
      displayName: "Copy editor",
      slug: "copy-editor",
      role: "Edits posts",
    });
    const db = new DatabaseSync(join(server.home, "agentflow.db"));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      const at = new Date().toISOString();
      const item = db.prepare(
        "INSERT INTO inbox_items (id, kind, status, title, project_id, created_at, updated_at) VALUES (?, ?, 'open', ?, ?, ?, ?)",
      );
      item.run("wait-1", "triage", "Pick a direction", busy, at, at);
      item.run("note-1", "message", "Build finished", busy, at, at);
      db.prepare(
        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-ask', ?, 'custom', 'chain-ask', 'owner', 0, 2, 1, 'WAITING_APPROVAL', 1000, ?, ?)",
      ).run(bot.botId, Date.now(), Date.now());
      db.prepare(
        "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at) VALUES ('ask-1', ?, 'run-ask', 'act-1', 'write_scoped', ?, 1, 'pending', ?, ?)",
      ).run(bot.botId, "a".repeat(64), Date.now(), Date.now() + 3_600_000);
    } finally {
      db.close();
    }

    await page.goto(`${server.url}/projects/${busy}`);
    await expect(sidebar.getByTestId("sidebar-inbox-total-badge")).toHaveText("2");
    await expect(page.getByTestId("statusbar-needs-you")).toHaveText(/ 2$/);
    await sidebar.getByRole("button", { name: /^(Collapse sidebar|사이드바 접기)$/ }).click();
    const rail = page.getByTestId("app-sidebar-rail");
    await expect(rail.getByRole("link", { name: /^(확인|Confirm)$/ })).toHaveText("2");

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByTestId("mobile-tab-inbox-count")).toHaveText("2");
  } finally {
    await server.stop();
  }
});
