import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("disabled reply style keeps personal examples private on real af-desk-server", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const requests: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (url.pathname.startsWith("/api/personal-assist/")) requests.push(url.pathname);
    });
    await page.goto(server.launchUrl);
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);
    const snapshot = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapshot.ok()).toBe(true);
    expect((await snapshot.json()).capabilities.items["personal_assist.reply_style"]).toEqual({
      state: "unavailable",
      reason: "disabled",
    });
    for (const [route, anchor] of [
      ["general", "response-style-preset-selector"],
      ["network", "network-settings"],
      ["general", "response-style-preset-selector"],
    ] as const) {
      const ready = page.waitForResponse(
        (r) => new URL(r.url()).pathname === "/api/snapshot" && r.ok(),
      );
      await page.goto(`${server.url}/settings/${route}`);
      await ready;
      await expect(page.getByTestId(anchor)).toBeVisible();
      if (route === "general") {
        await page
          .getByTestId(anchor)
          .getByRole("button", { name: /^(Custom|직접 입력)$/ })
          .click();
        await expect(page.getByTestId("response-style-custom-textarea")).toBeVisible();
      }
      await expect(
        page.getByText(/개인 답장 예문|Personal reply examples|Reply example access/),
      ).toHaveCount(0);
      expect(requests).toEqual([]);
    }
  } finally {
    await server.stop();
  }
});
