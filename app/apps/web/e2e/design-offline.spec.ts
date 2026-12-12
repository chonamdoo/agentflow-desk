import { expect, type Page, test } from "@playwright/test";

async function expectConnection(page: Page, online: boolean) {
  const device = page.locator(".bar .device");
  const status = page.locator(".status").getByRole("status");
  const label = online ? "연결됨" : "오프라인";
  await expect(device).toContainText(label);
  await expect(device).toHaveAccessibleName(
    online ? "Studio Mac 연결됨" : "Studio Mac 오프라인 · 다시 연결",
  );
  if (online) {
    await expect(device).toHaveAttribute("aria-haspopup", "dialog");
    await expect(device).not.toHaveAttribute("data-path", "restore");
  } else {
    await expect(device).not.toHaveAttribute("aria-haspopup");
  }
  await expect(status).toHaveText(label);
  await expect(status).toHaveAccessibleName(label);
  for (const indicator of [device, status]) {
    const colors = await indicator.evaluate(
      (element, token) => {
        const color = getComputedStyle(element).getPropertyValue(token).trim();
        const channels = color
          .slice(1)
          .match(/../g)
          ?.map((value) => Number.parseInt(value, 16));
        return [
          getComputedStyle(element, "::before").backgroundColor,
          `rgb(${channels?.join(", ")})`,
        ];
      },
      online ? "--good" : "--bad",
    );
    expect(colors[0]).toBe(colors[1]);
  }
}

for (const [platform, width, height] of [
  ["웹", 1280, 800],
  ["Mac", 1440, 900],
] as const) {
  for (const theme of ["light", "dark"]) {
    test(`offline preview: ${platform} ${theme}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      const url = new URL(
        `../../../../design/ui/agentflow/AgentFlow.html?p=${platform}&theme=${theme}`,
        import.meta.url,
      );
      await page.goto(`${url}&flow=addressed`);
      await expectConnection(page, true);
      await page.locator('[data-path="network"]').click();
      await page.locator('[data-path="sever"]').click();
      await expectConnection(page, false);
      await page.locator(".bar .device").click();
      await expectConnection(page, true);
      await page.goto(`${url}&flow=offline`);
      const reply = page.getByRole("textbox", { name: "답장" });
      const receipts = page.getByRole("log").getByText(/요청을 받았습니다\./);
      await expect(page.locator(".path-send")).toBeDisabled();
      await reply.press("Enter");
      await expect(receipts).toHaveCount(0);
      await page.locator(".path-notice").getByRole("button", { name: "다시 연결" }).click();
      await expectConnection(page, true);
      await expect(receipts).toHaveCount(0);
      await expect(reply).toHaveValue("@PR 리뷰 재연결 테스트 결과를 정리해 줘.");
      await expect(page.locator('[data-path="reply"]')).toContainText("PR 리뷰만 답장");
      await expect(page.locator(".path-file")).toContainText("재연결.txt");
      await page.locator('.path-notice [data-path="send"]').click();
      await expect(receipts).toHaveCount(1);
      await page.goto(`${url}&flow=offline&s=review`);
      await page.getByRole("button", { name: "확인", exact: true }).click();
      await page.getByRole("button", { name: "변경 승인", exact: true }).click();
      await expect(page.getByText("연결 후 다시 시도하세요.")).toBeVisible();
      await expect(page.getByRole("region", { name: "확인" })).toContainText("승인 대기");
    });
  }
}
