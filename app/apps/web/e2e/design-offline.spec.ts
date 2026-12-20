import { expect, type FrameLocator, type Locator, test } from "@playwright/test";

async function expectIndicatorColor(target: Locator, token: "--good" | "--bad" | "--accent") {
  const colors = await target.evaluate((element, token) => {
    const style = getComputedStyle(element);
    const value = style.getPropertyValue(token).trim();
    const channels = value
      .slice(1)
      .match(/../g)
      ?.map((hex) => Number.parseInt(hex, 16));
    const dot = getComputedStyle(element, "::before");
    return {
      visibleDot:
        dot.display !== "none" &&
        dot.visibility === "visible" &&
        dot.content !== "none" &&
        Number.parseFloat(dot.width) > 0 &&
        Number.parseFloat(dot.height) > 0,
      actual: token === "--accent" ? style.color : dot.backgroundColor,
      expected: `rgb(${channels?.join(", ")})`,
    };
  }, token);
  if (token !== "--accent") expect(colors.visibleDot).toBe(true);
  expect(colors.actual).toBe(colors.expected);
}

async function expectConnection(page: FrameLocator, state: "connected" | "offline" | "restored") {
  const device = page.locator(".bar .device");
  const network = page.locator('[data-path="network"]');
  const notice = page.locator(".path-notice");
  const offline = state === "offline";
  await expect(device).toBeVisible();
  await expect(device).toHaveText(offline ? "오프라인" : "Studio Mac 연결됨");
  await expect(device).toHaveAccessibleName(
    offline ? "Studio Mac 오프라인 · 다시 연결" : "Studio Mac 연결됨",
  );
  await expect(network).toBeVisible();
  await expect(network).toHaveAccessibleName(offline ? "다시 연결" : "기기 연결");
  await expectIndicatorColor(device, offline ? "--bad" : "--good");
  if (offline) {
    await expect(device).not.toHaveAttribute("aria-haspopup");
    await expect(device).toHaveAttribute("data-path", "restore");
  } else {
    await expect(device).toHaveAttribute("aria-haspopup", "dialog");
    await expect(device).not.toHaveAttribute("data-path", "restore");
  }
  if (state === "connected") {
    await expect(notice).toHaveCount(0);
    return;
  }
  await expect(notice).toBeVisible();
  await expect(notice).toMatchAriaSnapshot(`
    - status:
      - text: ${offline ? "오프라인 · 초안 보관 중" : "연결 복구됨 · 전송 전"}
      - button "${offline ? "다시 연결" : "다시 보내기"}"
  `);
  await expectIndicatorColor(notice, "--accent");
  await expect(page.locator(".path-send")).toBeEnabled({ enabled: !offline });
}

for (const [platform, width, height] of [
  ["Web", 1280, 800],
  ["Mac", 1440, 900],
] as const) {
  for (const theme of ["light", "dark"]) {
    test(`offline preview: ${platform} ${theme}`, async ({ page: preview }) => {
      await preview.setViewportSize({ width, height });
      const page = preview.frameLocator("#viewport iframe");
      const url = new URL(
        `../../../../design/ui/agentflow/index.html?embed&device=${platform}&theme=${theme}`,
        import.meta.url,
      );
      const reply = page.getByRole("textbox", { name: "답장" });
      const receipts = page.getByRole("log").getByText("PR 리뷰에게 답장 요청", { exact: true });
      const expectUnsentDraft = async () => {
        await expect(receipts).toHaveCount(0);
        await expect(reply).toHaveValue("@PR 리뷰 재연결 테스트 결과를 정리해 줘.");
        await expect(page.locator('[data-path="reply"]')).toContainText("PR 리뷰만 답장");
        await expect(page.locator(".path-file")).toContainText("재연결.txt");
      };
      await preview.goto(`${url}&screen=flow-addressed`);
      await expectConnection(page, "connected");
      await page.locator('[data-path="network"]').click();
      await page.locator('[data-path="sever"]').click();
      await expectConnection(page, "offline");
      await page.locator(".bar .device").click();
      await expectConnection(page, "restored");
      await expectUnsentDraft();
      await preview.goto(`${url}&screen=flow-offline`);
      await expectConnection(page, "offline");
      await expect(page.locator(".path-send")).toBeDisabled();
      await reply.press("Enter");
      await expect(receipts).toHaveCount(0);
      await page.locator(".path-notice").getByRole("button", { name: "다시 연결" }).click();
      await expectConnection(page, "restored");
      await expectUnsentDraft();
      await page.locator('.path-notice [data-path="send"]').click();
      await expect(receipts).toHaveCount(1);
      await expectConnection(page, "connected");
      await expect(page.getByRole("log").getByText(/지정 답장 · 예시 1\/1/)).toHaveCount(1);
      await preview.goto(`${url}&s=review&screen=flow-offline`);
      await page.getByRole("button", { name: "확인", exact: true }).click();
      await page.getByRole("button", { name: "변경 승인", exact: true }).click();
      await expect(page.getByText("연결 후 다시 시도하세요.")).toBeVisible();
      await expect(page.getByRole("region", { name: "확인" })).toContainText("승인 대기");
    });
  }
}
