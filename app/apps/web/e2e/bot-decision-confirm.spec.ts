import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("one decision can be confirmed and stays confirmed when another is added", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);
    const settings = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    expect(settings.ok(), await settings.text()).toBe(true);
    const created = await page.request.post(`${server.url}/api/bots`, {
      headers,
      data: { displayName: "일정 도우미", slug: "decision-bot", role: "일정을 챙긴다" },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { bot } = (await created.json()) as { bot: { botId: string } };
    const dashboardUrl = `${server.url}/api/bots/${encodeURIComponent(bot.botId)}/dashboard`;

    const open = async () => {
      await page.goto(`${server.url}/bots`);
      await page.getByText("일정 도우미").first().click();
      await page
        .getByRole("button", { name: /^설정( 열기)?$/ })
        .first()
        .click();
      const title = page.getByTestId("bot-dashboard-decision-title-input");
      await expect(page.getByTestId("inspector-disclosure-dashboard")).toBeVisible();
      if (!(await title.isVisible())) await page.getByTestId("bot-dashboard-state").click();
      await expect(title).toBeVisible();
    };
    const saved = async () => {
      const res = await page.request.get(dashboardUrl, { headers });
      const body = (await res.json()) as {
        decisionItems: Array<{ title: string; reason: string; status: string }>;
      };
      return body.decisionItems.map((d) => [d.title, d.reason, d.status]);
    };

    await page.goto(server.launchUrl);
    await open();
    const section = page.getByTestId("bot-dashboard-decisions-section");
    await page.getByTestId("bot-dashboard-decision-title-input").fill("회의는 화요일에 한다");
    await page.getByTestId("bot-dashboard-decision-reason-input").fill("모두 되는 날");
    await page.getByTestId("bot-dashboard-decision-submit-btn").click();
    await expect(section).toContainText("회의는 화요일에 한다");
    await page.getByTestId("bot-dashboard-decision-title-input").fill("알림은 하루 한 번 보낸다");
    await page.getByTestId("bot-dashboard-decision-submit-btn").click();
    await expect(section).toContainText("알림은 하루 한 번 보낸다");
    await expect(section).toContainText("회의는 화요일에 한다");

    await page.getByRole("button", { name: "회의는 화요일에 한다 확정하기" }).click();
    await expect(page.getByRole("button", { name: "회의는 화요일에 한다 확정하기" })).toHaveCount(
      0,
    );
    await expect(section.getByText("확정", { exact: true })).toHaveCount(1);
    expect(await saved()).toEqual([
      ["회의는 화요일에 한다", "모두 되는 날", "resolved"],
      ["알림은 하루 한 번 보낸다", "", "open"],
    ]);

    await open();
    await expect(section.getByText("확정", { exact: true })).toHaveCount(1);
    await page.getByTestId("bot-dashboard-decision-title-input").fill("보고는 금요일에 한다");
    await page.getByTestId("bot-dashboard-decision-submit-btn").click();
    await expect(section).toContainText("보고는 금요일에 한다");
    expect((await saved()).map((d) => d[2])).toEqual(["resolved", "open", "open"]);
  } finally {
    await server.stop();
  }
});
