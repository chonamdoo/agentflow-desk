import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("real server bot dashboard lifecycle and bot memory CRUD/pack/expire", async ({ page }) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);

    const created = await page.request.post(`${server.url}/api/bots`, {
      headers,
      data: {
        displayName: "Wave3 Parity Bot",
        slug: "wave3-parity-bot",
        role: "Tracks milestones and memory",
      },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const createdJson = (await created.json()) as { bot: { botId: string } };
    const botId = createdJson.bot.botId;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await expect(page.getByText("Wave3 Parity Bot").first()).toBeVisible();
    await page.getByText("Wave3 Parity Bot").first().click();

    const inspectorBtn = page.getByRole("button", { name: /설정|인스펙터|Inspector/i }).first();
    if (await inspectorBtn.isVisible()) {
      await inspectorBtn.click();
    }
    await expect(page.getByTestId("bot-inspector")).toBeVisible();

    await expect(page.getByTestId("bot-dashboard-state")).toHaveText("empty");
    await page.getByTestId("bot-dashboard-goal-input").fill("Ship Wave 3 web parity");
    await page.getByTestId("bot-dashboard-milestone-input").fill("Wire dashboard and memory");
    await page.getByTestId("bot-dashboard-preview-btn").click();
    await expect(page.getByTestId("bot-dashboard-preview-box")).toBeVisible();

    await page.getByTestId("bot-dashboard-confirm-btn").click();
    await expect(page.getByTestId("bot-dashboard-state")).toHaveText("confirmed");

    await page.getByTestId("bot-dashboard-metric-id-input").fill("open_issues");
    await page.getByTestId("bot-dashboard-metric-label-input").fill("Open Issues");
    await page.getByTestId("bot-dashboard-metric-value-input").fill("0");
    await page.getByTestId("bot-dashboard-metric-submit-btn").click();
    await expect(page.getByTestId("bot-dashboard-metric-open_issues")).toContainText("0");

    await page.getByTestId("bot-dashboard-decision-title-input").fill("Keep strict Zod");
    await page.getByTestId("bot-dashboard-decision-submit-btn").click();
    await expect(page.getByTestId("bot-dashboard-decisions-section")).toContainText(
      "Keep strict Zod",
    );

    await page.getByTestId("bot-dashboard-diagnostics-btn").click();
    await expect(page.getByTestId("bot-dashboard-diagnostics-panel")).toContainText(
      "redacted=true",
    );

    await page.getByTestId("bot-dashboard-delete-btn").click();
    await expect(page.getByTestId("bot-dashboard-deleted")).toBeVisible();
    await page.getByTestId("bot-dashboard-restore-btn").click();
    await expect(page.getByTestId("bot-dashboard-state")).toHaveText("confirmed");

    const memoryTab = page.getByRole("tab", { name: /도구|관리|설정/i }).nth(1);
    if (await memoryTab.isVisible()) {
      await memoryTab.click();
    }
    const memoryDisclosure = page.getByTestId("inspector-disclosure-memory");
    await expect(memoryDisclosure).toBeVisible();
    await memoryDisclosure.locator("summary").click();

    await page.getByTestId("bot-memory-title-input").fill("Deploy rule");
    await page.getByTestId("bot-memory-body-input").fill("Always run lint-diff before commit");
    await page.getByTestId("bot-memory-add-btn").click();
    await expect(page.getByTestId("bot-memory-list")).toContainText("Deploy rule");

    await page.getByTestId("bot-memory-pack-btn").click();
    await expect(page.getByTestId("bot-memory-pack-preview")).toContainText("Deploy rule");

    await page.getByTestId("bot-memory-expire-btn").click();
    await expect(page.getByTestId("bot-memory-notice")).toContainText("expired=");

    const memCheck = await page.request.get(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/memory`,
      {
        headers,
      },
    );
    expect(memCheck.ok(), await memCheck.text()).toBe(true);
  } finally {
    await server.stop();
  }
});
