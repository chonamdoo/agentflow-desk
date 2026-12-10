import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const PR9_CAPABILITY_IDS = [
  "bots.workflow_handoff_steps",
  "bots.workflow_triggers_skills",
  "bots.routine_run_once_on_wake",
  "automations.extended_guards",
  "af.stage_models",
  "af.parallel_review",
  "af.effort_max",
  "sessions.pr_feedback",
  "settings.utility_model",
  "channels.webhook_bot_wake",
] as const;

async function api<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

test("ADR-0035 PR9: real af-desk-server disables 10 capability flags and web hides those surfaces", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server: E2eServer = await startE2eServer({ useAfStub: true });
  const screenshotDir = process.env.AF_PR9_SCREENSHOT_DIR ?? "";
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});

    const snap = await api<{
      capabilities?: { items?: Record<string, { state: string; reason?: string }> };
    }>(server, page, "GET", "/snapshot");
    for (const id of PR9_CAPABILITY_IDS) {
      expect(snap.capabilities?.items?.[id]).toEqual({
        state: "unavailable",
        reason: "disabled",
      });
    }

    await test.step("Settings hides prFeedback row, UtilitySettings, and utility rail item", async () => {
      await page.goto(`${server.url}/settings/general`);
      const rail = page.getByTestId("settings-rail");
      await expect(rail).toBeVisible();
      await expect(rail).not.toContainText("Utility");
      await expect(rail).not.toContainText("보조 모델");
      await expect(page.getByTestId("settings-pr-feedback-row")).toHaveCount(0);
      await expect(page.getByTestId("settings-utility-model-section")).toHaveCount(0);
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-settings.png"),
          fullPage: true,
        });
      }
    });

    await test.step("Channels catalog hides webhook ingress card while keeping inbound email card visible", async () => {
      await page.goto(`${server.url}/channels`);
      await page.getByTestId("channels-tab-catalog").click();
      await expect(page.getByTestId("catalog-inbound-email-card")).toBeVisible();
      await expect(page.getByTestId("catalog-webhook-ingress-card")).toHaveCount(0);
      if (screenshotDir) {
        await page.screenshot({
          path: join(screenshotDir, "af-adr35-pr9-channels.png"),
          fullPage: true,
        });
      }
    });
  } finally {
    await server.stop();
  }
});
