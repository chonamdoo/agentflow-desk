import { rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const HOST = "desk.example-tailnet.ts.net";

const tailscale = (state: string, offline: string) => `#!/bin/sh
if [ "$1 $2" = "status --json" ]; then
  if [ -f '${offline}' ]; then
    printf '{"BackendState":"Stopped"}\\n'
  else
    printf '{"BackendState":"Running","CertDomains":["${HOST}"],"Self":{"DNSName":"${HOST}.","TailscaleIPs":["100.64.0.9"]}}\\n'
  fi
  exit 0
fi
if [ "$1 $2 $3" = "serve status --json" ]; then
  if [ -s '${state}' ]; then
    IFS='|' read -r port target < '${state}'
    printf '{"Web":{"${HOST}:%s":{"Handlers":{"/":{"Proxy":"%s"}}}}}\\n' "$port" "$target"
  else
    printf '{}\\n'
  fi
  exit 0
fi
if [ "$1 $2" = "serve --bg" ]; then
  printf '%s|%s\\n' "\${4#--https=}" "$5" > '${state}'
  exit 0
fi
[ "$1" = "serve" ] && : > '${state}' && exit 0
exit 1
`;

test("the phone pairing code says when it ends and goes away then", async ({ page }) => {
  let offline = "";
  const server = await startE2eServer({
    env: (base, env) => {
      const bin = join(base, "tailscale-stub");
      offline = join(base, "tailscale-offline");
      writeFileSync(bin, tailscale(join(base, "tailscale-serve"), offline), { mode: 0o755 });
      writeFileSync(offline, "");
      return { ...env, AFDESK_TAILSCALE_BIN: bin };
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
    const { expiresAt } = await (await answer).json();
    const left = Date.parse(expiresAt) - (await page.evaluate(() => Date.now()));
    expect(left).toBeGreaterThan(280_000);
    expect(left).toBeLessThanOrEqual(300_000);
    await expect(page.getByTestId("tailscale-pair-expiry")).toHaveText(
      /\d{2}:\d{2}까지 한 번만 쓸 수 있어요\.$/,
    );
    const card = page.getByTestId("tailscale-pairing-card");
    const first = await card.getByTestId("tailscale-pair-uri").textContent();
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
