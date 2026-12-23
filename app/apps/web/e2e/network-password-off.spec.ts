import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { withTailscaleStub } from "./support/tailscale-stub";

test("password access stays off on a real server and nothing is sent", async ({ page }) => {
  const server = await startE2eServer({
    env: (base, env) => withTailscaleStub(base, env).env,
  });
  const api = async (method: string, path: string, data: object) => {
    const res = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    expect(res.ok(), `${method} ${path}: ${res.status()}`).toBe(true);
  };
  const sent: string[] = [];
  page.on("request", (req) => {
    const path = new URL(req.url()).pathname;
    if (req.method() !== "GET" && (path === "/api/network" || path === "/api/network/password")) {
      sent.push(`${req.method()} ${path}`);
    }
  });
  try {
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    await page.goto(`${server.url}/settings/network`);

    const settings = page.getByTestId("network-settings");
    const toggle = page.getByTestId("network-toggle");
    await expect(toggle).toBeDisabled();
    await expect(toggle).not.toBeChecked();
    await expect(page.getByTestId("network-password-input")).toBeDisabled();
    await expect(page.getByRole("button", { name: "비밀번호 설정" })).toBeDisabled();
    await expect(page.getByRole("button", { name: "자동 만들기" })).toBeDisabled();
    await expect(settings).toContainText(
      "비밀번호 접속은 꺼 두었어요. 휴대폰은 Tailscale로 연결하세요.",
    );
    await expect(settings).not.toContainText("저장된 비밀번호가 있지만");

    await api("POST", "/network/password", { password: "maple river quiet orbit candle" });
    await api("PUT", "/network", { enabled: true });
    await page.reload();
    await expect(settings).toContainText("저장된 비밀번호가 있지만 지금은 쓰이지 않아요.");
    await expect(toggle).toBeDisabled();
    await expect(toggle).not.toBeChecked();
    await toggle.click({ force: true });
    await page.getByRole("button", { name: "바꾸기" }).click({ force: true });
    await page.getByRole("button", { name: "자동 만들기" }).click({ force: true });
    await expect(toggle).not.toBeChecked();
    expect(sent).toEqual([]);

    const addresses = page.getByTestId("network-address");
    await expect(addresses).toHaveCount(1);
    await expect(settings).toContainText(
      "Tailscale 모바일 인그레스를 켜면 Tailscale 주소가 여기에 표시돼요.",
    );
    await page.getByTestId("tailscale-toggle").click();
    await expect(page.getByTestId("tailscale-toggle")).toBeChecked();
    await page.reload();
    await expect(addresses).toHaveCount(2);
    await expect(addresses.nth(1)).toContainText("desk.example-tailnet.ts.net");
    await expect(addresses.nth(1).getByTestId("qr-code")).toBeVisible();
    await expect(toggle).toBeDisabled();
  } finally {
    await server.stop();
  }
});
