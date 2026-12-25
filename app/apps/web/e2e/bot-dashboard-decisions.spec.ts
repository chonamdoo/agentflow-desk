import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("adding a decision keeps the ones already saved", async ({ page }) => {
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
      displayName: "Admissions helper",
      slug: "admissions-helper",
      role: "Answers application questions",
    })) as { bot: { botId: string } };
    const dashboard = `/bots/${encodeURIComponent(bot.botId)}/dashboard`;
    await post(`${dashboard}/decisions`, {
      decisionItems: [
        {
          itemId: "deadline",
          title: "Close applications on the 20th",
          reason: "The review takes ten days",
          status: "resolved",
          evidenceLinks: [{ kind: "work_item", targetId: "wi-1", label: "Schedule" }],
        },
      ],
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await page.getByText("Admissions helper").first().click();
    await page
      .getByRole("button", { name: /^설정( 열기)?$/ })
      .first()
      .click();
    const section = page.getByTestId("bot-dashboard-decisions-section");
    await expect(section).toContainText("Close applications on the 20th");

    await post(`${dashboard}/decisions`, {
      decisionItems: [
        {
          itemId: "deadline",
          title: "Close applications on the 20th",
          reason: "The review takes ten days",
          status: "resolved",
          evidenceLinks: [{ kind: "work_item", targetId: "wi-1", label: "Schedule" }],
        },
        { itemId: "phone", title: "Answer by phone too", status: "open" },
      ],
    });
    for (const title of ["Send a reminder first", "Reply in Korean"]) {
      await page.getByTestId("bot-dashboard-decision-title-input").fill(title);
      await page.getByTestId("bot-dashboard-decision-submit-btn").click();
      await expect(section).toContainText(title);
    }

    const saved = await page.request.get(`${server.url}/api${dashboard}`, { headers });
    const { decisionItems } = (await saved.json()) as {
      decisionItems: Array<{ itemId: string; title: string }>;
    };
    expect(decisionItems.map((item) => item.title)).toEqual([
      "Close applications on the 20th",
      "Answer by phone too",
      "Send a reminder first",
      "Reply in Korean",
    ]);
    expect(new Set(decisionItems.map((item) => item.itemId)).size).toBe(4);
    expect(decisionItems[0]).toMatchObject({
      itemId: "deadline",
      reason: "The review takes ten days",
      status: "resolved",
      evidenceLinks: [{ kind: "work_item", targetId: "wi-1", label: "Schedule" }],
    });
    await expect(section.getByRole("listitem")).toHaveCount(4);
  } finally {
    await server.stop();
  }
});
