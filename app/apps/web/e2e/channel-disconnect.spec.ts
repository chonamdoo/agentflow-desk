import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("S-06: disconnect only the reviewed connector after explicit confirmation", async ({
  page,
}) => {
  const server = await startE2eServer({ pinPath: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const mail = "test-mail-865";
    const list = async () => {
      const response = await page.request.get(`${server.url}/api/connectors`, { headers });
      expect(response.ok()).toBe(true);
      const body = (await response.json()) as { connectors: { id: string }[] };
      return body.connectors.map(({ id }) => id).sort();
    };
    expect(
      (await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} })).ok(),
    ).toBe(true);
    expect(await list()).toEqual([]);
    expect(
      (
        await page.request.post(`${server.url}/api/connectors`, {
          headers,
          data: { id: mail, kind: "gmail", label: "Test mailbox" },
        })
      ).status(),
    ).toBe(201);
    expect(
      (
        await page.request.put(`${server.url}/api/channels/connectors/slack`, {
          headers,
          data: {
            label: "Test webhook",
            transportMode: "webhook",
            persistenceMode: "memory_only",
            secrets: {
              botToken: "xoxb-local-synthetic-test",
              webhookSecret: "isolated-local-webhook-test-01234567",
            },
          },
        })
      ).ok(),
    ).toBe(true);
    const deleted: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (request.method() === "DELETE") deleted.push(url.pathname + url.search);
    });
    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/channels`);
    const dialog = page.getByTestId("connector-disconnect-dialog");
    const gmail = page.getByTestId("unified-disconnect-btn-gmail");
    const slack = page.getByTestId("connector-disconnect-btn-slack");
    await gmail.click();
    await expect(dialog).toContainText(mail);
    await expect(dialog.getByTestId("disconnect-brand")).toHaveJSProperty("naturalWidth", 43);
    await page.getByTestId("connector-disconnect-cancel").click();
    await expect(dialog).toBeHidden();
    await expect(gmail).toBeFocused();
    await slack.click();
    await expect(dialog).toContainText("Slack");
    await expect(dialog.getByTestId("disconnect-brand")).toHaveJSProperty("naturalWidth", 43);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(slack).toBeFocused();
    expect(deleted).toEqual([]);
    expect(await list()).toEqual(["slack", mail]);
    await gmail.click();
    await page.getByTestId("connector-disconnect-confirm").click();
    await expect(gmail).toHaveCount(0);
    expect(deleted).toEqual([`/api/connectors/${mail}`]);
    expect(await list()).toEqual(["slack"]);
    await slack.click();
    await expect(page.getByTestId("connector-disconnect-target")).toContainText("slack");
    await page.getByTestId("connector-disconnect-confirm").click();
    await expect(slack).toHaveCount(0);
    expect(deleted).toEqual([
      `/api/connectors/${mail}`,
      "/api/channels/connectors/slack?connectorId=slack",
    ]);
    expect(await list()).toEqual([]);
  } finally {
    await server.stop();
  }
});
