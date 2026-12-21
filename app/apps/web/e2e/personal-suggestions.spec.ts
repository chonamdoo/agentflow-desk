import { expect, test } from "@playwright/test";
import { enSettings } from "../src/lib/i18n/messages/en-settings";
import { koSettings } from "../src/lib/i18n/messages/ko-settings";
import { startE2eServer } from "./support/server";

test("disabled personal assist blocks all 5 suggestion endpoints with 503 and hides UI", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    const prefsRes = await page.request.get(
      `${server.url}/api/personal-assist/preferences?accountId=acct-1`,
      { headers },
    );
    expect(prefsRes.status()).toBe(503);
    expect(prefsRes.headers()["cache-control"]).toBe("no-store");
    expect((await prefsRes.json()).error).toMatchObject({
      code: "capability_unavailable",
      capability: "personal_assist.reply_style",
      reason: "disabled",
    });

    for (const [path, data] of [
      ["/api/personal-assist/preferences/opt-in", { accountId: "acct-1" }],
      [
        "/api/personal-assist/suggestions/evaluate",
        { accountId: "acct-1", deviceId: "dev-1", requestId: "req-1" },
      ],
      ["/api/personal-assist/suggestions/sug-1/shown", { deviceId: "dev-1" }],
      ["/api/personal-assist/suggestions/sug-1/feedback", { action: "dismiss" }],
    ] as const) {
      const res = await page.request.post(`${server.url}${path}`, { headers, data });
      expect(res.status(), path).toBe(503);
      expect(res.headers()["cache-control"], path).toBe("no-store");
      expect((await res.json()).error, path).toMatchObject({
        code: "capability_unavailable",
        capability: "personal_assist.reply_style",
        reason: "disabled",
      });
    }

    const personalRequests: string[] = [];
    page.on("request", (req) => {
      const { pathname } = new URL(req.url());
      if (pathname.startsWith("/api/personal-assist/")) {
        personalRequests.push(`${req.method()} ${pathname}`);
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/general`);
    await expect(page.getByTestId("response-style-preset-selector")).toBeVisible();
    await expect(page.getByTestId("personal-suggestions-section")).toHaveCount(0);
    for (const copy of [koSettings, enSettings]) {
      await expect(page.getByText(copy["settings.personalSuggestions.title"])).toHaveCount(0);
    }
    expect(personalRequests).toEqual([]);
  } finally {
    await server.stop();
  }
});
