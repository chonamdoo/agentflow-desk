import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("picking a response style shows how it sounds and what is in use", async ({ page }, info) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/general`);
    const section = page.getByTestId("response-style-section");
    const example = section.getByTestId("response-style-example");
    const inUse = section.getByText("지금 이 말투를 쓰고 있어요.");
    await section.scrollIntoViewIfNeeded();
    await expect(example).toHaveText(
      "신청 화면에 모집 기간을 넣었어요. 검사 4개도 모두 통과했어요.",
    );
    await expect(inUse).toBeVisible();
    await section.getByRole("button", { name: "친근 · 협업형" }).click();
    await expect(example).toContainText("이어서 안내 글도 고칠까요?");
    await expect(inUse).toBeVisible();
    await section.screenshot({ path: info.outputPath("friendly.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    await section.screenshot({ path: info.outputPath("narrow.png"), animations: "disabled" });
    await section.getByRole("button", { name: "직접 입력" }).click();
    await expect(example).toHaveCount(0);
    await expect(inUse).toHaveCount(0);
    await section.getByRole("textbox").fill("핵심만 세 줄로 알려 줘.");
    await section.getByRole("button", { name: "말투 적용" }).click();
    await expect(inUse).toBeVisible();
    await page.emulateMedia({ colorScheme: "dark" });
    await section.screenshot({ path: info.outputPath("custom.png"), animations: "disabled" });
    await page.reload();
    await expect(inUse).toBeVisible();
    await expect(section.getByRole("textbox")).toHaveValue("핵심만 세 줄로 알려 줘.");
  } finally {
    await server.stop();
  }
});
