import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { withTailscaleStub } from "./support/tailscale-stub";

test("the page header takes the page background and the password card speaks Korean", async ({
  page,
}) => {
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
    return res.json().catch(() => null);
  };
  const background = (selector: string) =>
    page
      .locator(selector)
      .first()
      .evaluate((el) => getComputedStyle(el).backgroundColor);
  try {
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    await api("POST", "/projects", { path: server.repo });
    const listed = await page.request.fetch(`${server.url}/api/projects`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    const body = await listed.json();
    const projectId: string = (body.projects ?? body)[0].id;

    for (const theme of ["light", "dark"]) {
      await api("PATCH", "/settings", { appearance: { theme } });
      for (const path of ["/channels", "/schedules", `/projects/${projectId}/new`]) {
        await page.goto(`${server.url}${path}`);
        await expect(page.locator("header.ph").first()).toBeVisible();
        await expect
          .poll(async () => [await background("header.ph"), await background("body")])
          .toEqual(
            theme === "dark"
              ? ["rgb(16, 20, 28)", "rgb(16, 20, 28)"]
              : ["rgb(246, 248, 251)", "rgb(246, 248, 251)"],
          );
      }
    }

    await page.goto(`${server.url}/settings/network`);
    const input = page.getByTestId("network-password-input");
    await expect(input).toHaveAttribute("placeholder", "비밀번호를 정하세요");
    await expect(page.getByRole("button", { name: "비밀번호 설정" })).toBeVisible();
    await expect(page.getByRole("button", { name: "자동 만들기" })).toBeVisible();
    await expect(page.getByText("15자 이상으로 정하세요.")).toBeVisible();
    await input.fill("short");
    await expect(page.getByRole("alert")).toContainText("15자 이상이어야 합니다(지금 5자).");
  } finally {
    await server.stop();
  }
});
