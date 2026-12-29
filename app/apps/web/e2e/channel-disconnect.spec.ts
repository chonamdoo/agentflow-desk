import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("S-06: disconnect only the reviewed connector after explicit confirmation, then pair a sender with the shown code", async ({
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
    await page.getByTestId("connections-channel-row-" + mail).click();
    await page.getByTestId("connections-channel-disconnect-btn").click();
    await page.getByRole("button", { name: "취소" }).click();
    expect(deleted).toEqual([]);
    expect(await list()).toEqual(["slack", mail]);
    await page.getByTestId("connections-channel-disconnect-btn").click();
    await page.getByTestId("connections-channel-disconnect-confirm").click();
    await expect(page.getByTestId("connections-channel-row-" + mail)).toHaveCount(0);
    expect(deleted).toEqual([`/api/connectors/${mail}`]);
    expect(await list()).toEqual(["slack"]);

    await page.getByTestId("channels-advanced-toggle").click();
    await page.getByTestId("channels-tab-connectors").click();
    const dialog = page.getByTestId("connector-disconnect-dialog");
    const slack = page.getByTestId("connector-disconnect-btn-slack");
    await slack.click();
    await expect(dialog).toContainText("Slack");
    await expect(dialog.getByTestId("disconnect-brand")).toHaveJSProperty("naturalWidth", 43);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(slack).toBeFocused();
    await slack.click();
    await expect(page.getByTestId("connector-disconnect-target")).toContainText("slack");
    await page.getByTestId("connector-disconnect-confirm").click();
    await expect(slack).toHaveCount(0);
    expect(deleted).toEqual([
      `/api/connectors/${mail}`,
      "/api/channels/connectors/slack?connectorId=slack",
    ]);
    expect(await list()).toEqual([]);

    await page.goto(`${server.url}/channels`);
    await page.getByTestId("channels-advanced-toggle").click();
    await page.getByTestId("channels-tab-pairings").click();
    await page.getByTestId("pairing-sender-input").fill("tg_user_42");
    await page.getByTestId("pairing-display-name-input").fill("Operator phone");
    await page.getByTestId("pairing-request-submit").click();
    const issued = page.getByTestId("pairing-confirmation-code-banner");
    await expect(issued).toBeVisible();
    const code = ((await issued.locator("code").textContent()) ?? "").trim();
    await page.getByTestId(/^confirm-code-input-/).fill(code);
    await page.getByTestId(/^confirm-pairing-btn-/).click();
    await expect(page.getByTestId(/^paired-record-/)).toContainText("Operator phone");
    await expect(issued).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
