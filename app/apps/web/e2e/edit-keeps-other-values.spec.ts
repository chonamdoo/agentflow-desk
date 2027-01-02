import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("editing one thing in a workflow leaves the rest of the record alone", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = async (method: string, path: string, data?: object) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        ...(data ? { data } : {}),
      });
      expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
      return res.json();
    };
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { bot } = await api("POST", "/bots", {
      slug: "keeps-values",
      displayName: "keeps-values",
      role: "editor",
    });
    const triggers = {
      schedule: { type: "schedule", cron: "15 7 * * 2", timezone: "America/New_York" },
      watch: { type: "watch", watchId: "inbox-watch" },
      event: { type: "event", event: "issue.opened" },
    };
    for (const [name, trigger] of Object.entries(triggers))
      await api("POST", `/bots/${bot.botId}/workflows`, {
        name,
        description: "처음 설명",
        enabled: false,
        trigger,
        skillIds: ["a-skill-this-screen-does-not-list"],
        steps: [
          {
            kind: "check",
            stepName: "ready",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            outputKey: "ready_out",
            addedLater: { keep: ["me"] },
          },
          { kind: "ask_owner", stepName: "ask", question: "괜찮아요?", outputKey: "answer" },
        ],
      });
    type Workflow = {
      name: string;
      version: number;
      definitionSha256: string;
      updatedAt: number;
      trigger: object;
      definition: { name: string; version: number; trigger: object };
    };
    const read = async (name: string) => {
      const { workflows } = await api("GET", `/bots/${bot.botId}/workflows`);
      const found = (workflows as Workflow[]).find((w) => w.name === name);
      expect(found, name).toBeTruthy();
      return found as Workflow;
    };
    const rest = ({ definitionSha256, updatedAt, version, ...record }: Workflow) => ({
      ...record,
      name: "",
      definition: { ...record.definition, name: "", version: 0 },
    });

    await page.goto(`${server.url}/bots/${bot.botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await panel.locator("summary").click();

    for (const name of Object.keys(triggers)) {
      const before = await read(name);
      const card = panel.locator('[data-testid^="workflow-card-"]').filter({ hasText: name });
      await card.getByRole("button", { name: "편집", exact: true }).click();
      await page.getByTestId("workflow-name-input").fill(`${name} renamed`);
      await page.getByTestId("workflow-save-btn").click();
      await expect(panel.getByText(`${name} renamed`)).toBeVisible();
      expect(rest(await read(`${name} renamed`))).toEqual(rest(before));
    }

    const before = await read("schedule renamed");
    const card = panel.locator('[data-testid^="workflow-card-"]').filter({ hasText: "schedule" });
    await card.getByRole("button", { name: "편집", exact: true }).click();
    await page.getByTestId("workflow-save-btn").click();
    await expect(page.getByTestId("workflow-editor-panel")).toHaveCount(0);
    const { updatedAt: _saved, ...unchanged } = await read("schedule renamed");
    const { updatedAt: _before, ...original } = before;
    expect(unchanged).toEqual(original);

    await card.getByRole("button", { name: "편집", exact: true }).click();
    await page.getByTestId("workflow-trigger-section").getByRole("textbox").fill("45 8 * * 1");
    await page.getByTestId("workflow-save-btn").click();
    await expect(page.getByTestId("workflow-editor-panel")).toHaveCount(0);
    const trigger = { ...triggers.schedule, cron: "45 8 * * 1" };
    expect(rest(await read("schedule renamed"))).toEqual(
      rest({ ...before, trigger, definition: { ...before.definition, trigger } }),
    );

    await page.getByTestId("workflow-create-btn").click();
    await page.getByTestId("workflow-name-input").fill("new seoul schedule");
    await page
      .getByTestId("workflow-trigger-section")
      .getByRole("combobox")
      .first()
      .selectOption("schedule");
    await page.getByTestId("workflow-timezone-select").selectOption("Asia/Seoul");
    const preview = page.getByTestId("workflow-schedule-preview");
    await expect(preview).toHaveAttribute("role", "status");
    await expect(preview).toContainText(/다음 3회:.*09:00.*09:00.*09:00/);
    await page.getByTestId("workflow-save-btn").click();
    const newCard = panel
      .locator('[data-testid^="workflow-card-"]')
      .filter({ hasText: "new seoul schedule" });
    await expect(newCard).toBeVisible();
    const created = await read("new seoul schedule");
    expect(created.trigger).toEqual({
      type: "schedule",
      cron: "0 9 * * 1-5",
      timezone: "Asia/Seoul",
    });
    await newCard.getByRole("button", { name: "편집", exact: true }).click();
    await expect(page.getByTestId("workflow-timezone-select")).toHaveValue("Asia/Seoul");
    await expect(preview).toHaveAttribute("role", "status");
    await expect(preview).toContainText(/다음 3회:.*09:00.*09:00.*09:00/);
  } finally {
    await server.stop();
  }
});

test("text typed into a file is still there after opening another file", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer();
  try {
    const api = (method: string, path: string, data: object) =>
      page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const added = await (await api("POST", "/projects", { path: server.repo })).json();
    await page.goto(`${server.url}/agents?tab=memory&project=global`);
    const editor = page.getByTestId("config-file-editor");
    const file = (path: string) => page.locator(`[data-config-path="${path}"]`);
    const typed = "text that is not saved yet";
    await file("CLAUDE.md").click();
    await expect(editor.locator(".cm-content")).toContainText("Global rules");
    await editor.locator(".cm-content").click();
    await page.keyboard.press("ControlOrMeta+End");
    await page.keyboard.type(typed);

    await file("INSTRUCTIONS.md").click();
    await expect(editor.locator(".cm-content")).not.toContainText(typed);
    await file("CLAUDE.md").click();
    await expect(editor.locator(".cm-content")).toContainText(typed);

    const scope = page.getByRole("combobox").filter({ hasText: /전역|Global|사용자|User/ });
    await scope.click();
    await page.getByRole("option", { name: added.project.name }).click();
    await expect(page).toHaveURL(/project=(?!global)/);
    await expect(editor.locator(".cm-content")).not.toContainText(typed);
    await page.getByRole("combobox").filter({ hasText: added.project.name }).click();
    await page.getByRole("option").first().click();
    await expect(page).toHaveURL(/project=global/);
    await file("CLAUDE.md").click();
    await expect(editor.locator(".cm-content")).toContainText(typed);

    await editor.getByRole("button", { name: "Revert" }).click();
    await expect(editor.locator(".cm-content")).not.toContainText(typed);
    await file("INSTRUCTIONS.md").click();
    await file("CLAUDE.md").click();
    await expect(editor.locator(".cm-content")).toContainText("Global rules");
    await expect(editor.locator(".cm-content")).not.toContainText(typed);
  } finally {
    await server.stop();
  }
});
