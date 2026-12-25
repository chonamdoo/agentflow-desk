import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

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

interface SavedSettings {
  sessions: { prFeedback: boolean };
  utilityModel: { provider: string; jobs: Record<string, boolean> };
}

async function savedSettings(server: E2eServer, page: Page) {
  const snapshot = await api<{ settings: SavedSettings }>(server, page, "GET", "/snapshot");
  return snapshot.settings;
}

test("PR feedback and utility model settings open, save and survive a server restart, and the PR feedback event starts automations", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer();
  const screenshotDir = process.env.AF_PR_FEEDBACK_SCREENSHOT_DIR ?? "";
  const shot = async (name: string) => {
    if (screenshotDir) await page.screenshot({ path: join(screenshotDir, name), fullPage: true });
  };
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    const snapshot = await api<{ capabilities: { items: Record<string, { state: string }> } }>(
      server,
      page,
      "GET",
      "/snapshot",
    );
    expect(snapshot.capabilities.items["sessions.pr_feedback"]).toEqual({ state: "available" });
    expect(snapshot.capabilities.items["settings.utility_model"]).toEqual({ state: "available" });

    const prSwitch = page.getByTestId("settings-pr-feedback-row").getByRole("switch");
    const titles = page
      .getByTestId("settings-utility-model-section")
      .getByRole("switch", { name: /Session titles|세션 제목/ });

    await test.step("switch PR feedback off", async () => {
      await page.goto(`${server.url}/settings/general`);
      await expect(prSwitch).toBeChecked();
      await expect(page.getByTestId("settings-followups-auto-help")).toContainText(
        /Only created when you pick a utility model|보조 모델을 직접 고른 때만 만들어요/,
      );
      await expect(page.getByTestId("settings-followups-utility-link")).toHaveAttribute(
        "href",
        "/settings/utility",
      );
      await shot("settings-pr-feedback.png");
      await prSwitch.click();
      await expect
        .poll(async () => (await savedSettings(server, page)).sessions.prFeedback)
        .toBe(false);
    });

    await test.step("switch one utility job off", async () => {
      await page.getByTestId("settings-followups-utility-link").click();
      await expect(page).toHaveURL(/\/settings\/utility$/);
      await expect(page.getByTestId("settings-utility-model-section")).toContainText(
        /On Auto no model runs|자동에서는 모델을 부르지 않고/,
      );
      await expect(titles).toBeChecked();
      await shot("settings-utility-model.png");
      await titles.click();
      await expect
        .poll(async () => (await savedSettings(server, page)).utilityModel.jobs.sessionTitles)
        .toBe(false);
    });

    await test.step("both choices are read back after a restart", async () => {
      await server.restart();
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/settings/general`);
      await expect(prSwitch).not.toBeChecked();
      await page.goto(`${server.url}/settings/utility`);
      await expect(titles).not.toBeChecked();
    });

    await test.step("an automation can start from PR feedback", async () => {
      const project = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
        path: server.repo,
      });
      const list = `${server.url}/projects/${encodeURIComponent(project.project.id)}/automations`;
      await page.goto(list);
      await page
        .getByRole("link", { name: /New automation|새 자동화/ })
        .first()
        .click();
      const editor = page.getByTestId("automation-editor");
      await editor.getByLabel(/^(Name|이름)$/).fill("Fix my pull request");
      await editor.getByRole("button", { name: /When something happens|일이 생겼을 때/ }).click();
      await editor.getByRole("combobox", { name: /^(Event|이벤트)$/ }).click();
      await page
        .getByRole("option", {
          name: /When a session's pull request needs a fix|세션의 PR에 수정이 필요할 때/,
        })
        .click();
      await editor.locator(".cm-content").click();
      await page.keyboard.type("Fix the pull request.");
      await shot("automation-pr-feedback-event.png");
      await page
        .getByRole("button", { name: /^(Create|Save|저장)/ })
        .first()
        .click();
      await expect
        .poll(async () => {
          const saved = await api<{
            automations: {
              automation: { name: string; trigger: { type: string; event?: string } };
            }[];
          }>(server, page, "GET", "/automations?format=list");
          return saved.automations.find((a) => a.automation.name === "Fix my pull request")
            ?.automation.trigger;
        })
        .toMatchObject({ type: "event", event: "session.pr_feedback" });
      await page.goto(list);
      await expect(page.getByText("Fix my pull request").first()).toBeVisible();
    });
  } finally {
    await server.stop();
  }
});
