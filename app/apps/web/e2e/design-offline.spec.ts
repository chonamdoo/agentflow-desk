import { expect, type FrameLocator, type Locator, test } from "@playwright/test";

async function expectTokenColor(
  target: Locator,
  property: "color" | "backgroundColor",
  token: "--af-done" | "--af-failed" | "--accent",
) {
  const colors = await target.evaluate(
    (element, { property, token }) => {
      const probe = document.createElement("i");
      probe.style.color = `var(${token}, transparent)`;
      element.append(probe);
      const expected = getComputedStyle(probe).color;
      probe.remove();
      return { actual: getComputedStyle(element)[property], expected };
    },
    { property, token },
  );
  expect(colors.expected).not.toBe("rgba(0, 0, 0, 0)");
  expect(colors.actual).toBe(colors.expected);
}

async function expectDeviceState(device: Locator, offline: boolean) {
  const dot = device.locator(".af-dot");
  if (offline) {
    await expect(device).toHaveText("다시 연결");
    await expect(dot).toHaveCount(0);
    await expectTokenColor(device, "color", "--af-failed");
    return;
  }
  await expect(device).toHaveText("");
  await expect(dot).toBeVisible();
  await expectTokenColor(dot, "backgroundColor", "--af-done");
}

async function expectConnection(page: FrameLocator, state: "connected" | "offline" | "restored") {
  const device = page.locator(".bar .device");
  const notice = page.locator(".path-notice");
  const offline = state === "offline";
  await expect(device).toBeVisible();
  await expect(device).toHaveAccessibleName(
    offline ? "Studio Mac 오프라인 · 다시 연결" : "Studio Mac 연결됨",
  );
  await expectDeviceState(device, offline);
  if (offline) {
    await expect(device).not.toHaveAttribute("aria-haspopup");
    await expect(device).toHaveAttribute("data-path", "restore");
  } else {
    await expect(device).toHaveAttribute("aria-haspopup", "dialog");
    await expect(device).toHaveAttribute("data-path", "network");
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
  await expectTokenColor(notice, "color", "--accent");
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
      await page.locator(".bar .device").click();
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
      await expect(page.getByRole("log").getByText(/지정 답장/)).toHaveCount(1);
      await preview.goto(`${url}&s=review&screen=flow-offline`);
      await page.getByRole("button", { name: "확인", exact: true }).click();
      await page.getByRole("button", { name: "변경 승인", exact: true }).click();
      await expect(page.getByText("연결 후 다시 시도하세요.")).toBeVisible();
      const pending = page.getByRole("region", { name: "확인", exact: true });
      await expect(pending).toContainText("확인 필요");
      await expect(pending.getByRole("button", { name: "변경 승인", exact: true })).toBeVisible();
    });
  }
}
