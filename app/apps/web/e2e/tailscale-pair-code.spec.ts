import { rmSync, writeFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { withTailscaleStub } from "./support/tailscale-stub";

test("the phone pairing code says when it ends and goes away then", async ({ page }) => {
  let offline = "";
  const server = await startE2eServer({
    env: (base, env) => {
      const stub = withTailscaleStub(base, env);
      offline = stub.offline;
      writeFileSync(offline, "");
      return stub.env;
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    await page.clock.install();
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/network`);
    const vpn = page.getByTestId("tailscale-vpn-probe");
    await expect(vpn).toContainText("연결 안 됨");
    rmSync(offline);
    await page.getByRole("button", { name: "다시 확인", exact: true }).click();
    await expect(vpn).toContainText("100.64.0.9");

    await page.getByTestId("tailscale-toggle").click();
    const answer = page.waitForResponse((res) => res.url().endsWith("/network/tailscale/pair"));
    await page.getByTestId("tailscale-pair-button").click();
    const { expiresAt, pairUri, verificationCode } = await (await answer).json();
    const left = Date.parse(expiresAt) - (await page.evaluate(() => Date.now()));
    expect(left).toBeGreaterThan(280_000);
    expect(left).toBeLessThanOrEqual(300_000);
    await expect(page.getByTestId("tailscale-pair-expiry")).toHaveText(
      /\d{2}:\d{2}까지 한 번만 쓸 수 있어요\.$/,
    );
    const card = page.getByTestId("tailscale-pairing-card");
    const first = await card.getByTestId("tailscale-pair-uri").textContent();
    await expect(card.getByTestId("tailscale-mobile-deeplink")).toHaveText(pairUri);
    await expect(card.getByTestId("tailscale-verification-code")).toHaveText(verificationCode);
    await page.clock.runFor(left + 2_000);
    await expect(card).toHaveCount(0);
    await expect(page.getByTestId("tailscale-pairing-expired")).toContainText(
      "이 QR 코드는 이제 쓸 수 없어요.",
    );
    const again = page.waitForResponse((res) => res.url().endsWith("/network/tailscale/pair"));
    await page.getByRole("button", { name: "새로 만들기", exact: true }).click();
    await again;
    await page.clock.setSystemTime(new Date());
    await expect(card).toBeVisible();
    await expect(card.getByTestId("tailscale-pair-uri")).not.toHaveText(first ?? "");
  } finally {
    await server.stop();
  }
});
