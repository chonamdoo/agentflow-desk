import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("the stopped note folds to one line and says why it can't start again", async ({
  page,
}, info) => {
  const server = await startE2eServer({
    env: (base, env) => {
      const file = join(base, "host-mode");
      writeFileSync(file, "boot-hold\n", "utf8");
      return { ...env, AFDESK_HEADLESS_HOST: "1", AFDESK_HOST_MODE_FILE: file };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);
    await page.goto(server.launchUrl);
    const note = page.getByTestId("host-mode-banner");
    await expect(note).toContainText("컴퓨터를 다시 켠 뒤 멈춰 있어요");
    await expect(note).toContainText("새 작업, 봇, 예약은 시작하지 않아요");
    await page.screenshot({ path: info.outputPath("open.png") });
    await note.getByRole("button", { name: "멈춘 채로 두기" }).click();
    await expect(note).not.toContainText("새 작업, 봇, 예약은 시작하지 않아요");
    await expect(note).toContainText("멈춰 있어요");
    await expect(note.getByRole("button", { name: "다시 시작" })).toBeEnabled();
    const status = await page.request.get(`${server.url}/api/host/status`, { headers });
    expect((await status.json()).mode).toBe("boot-hold");
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: info.outputPath("folded-narrow.png") });
    await note.getByRole("button", { name: "펼치기" }).click();
    await page.screenshot({ path: info.outputPath("open-narrow.png") });

    const restart = note.getByRole("button", { name: "다시 시작" });
    await page.route("**/api/host/resume", (route) => route.abort());
    await restart.click();
    await expect(note).toContainText("서버의 답을 받지 못했어요");
    await expect(restart).toBeEnabled();
    await page.screenshot({ path: info.outputPath("lost-narrow.png") });
    await page.unroute("**/api/host/resume");
    await restart.click();
    await expect(note).toContainText("이 서버는 앱에서 다시 시작할 수 없어요");
    await expect(restart).toBeVisible();
    await expect(restart).toBeEnabled();
    await page.screenshot({ path: info.outputPath("outside-narrow.png") });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.screenshot({ path: info.outputPath("outside.png") });
  } finally {
    await server.stop();
  }
});
