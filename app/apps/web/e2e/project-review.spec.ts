import { expect, test } from "@playwright/test";

test("project settings → code review shows a disconnected project without model or mutation calls", async ({
  page,
}, info) => {
  const url = process.env.CODEDEN_E2E_URL;
  const launch = process.env.CODEDEN_E2E_LAUNCH_URL;
  const token = process.env.CODEDEN_E2E_TOKEN;
  const repo = process.env.CODEDEN_E2E_REPO;
  if (!url || !launch || !token || !repo) throw new Error("Missing isolated server");
  const headers = { authorization: `Bearer ${token}` };
  await page.goto(launch);
  expect((await page.request.post(`${url}/api/setup/complete`, { headers, data: {} })).ok()).toBe(
    true,
  );
  const snapshot = await page.request.get(`${url}/api/snapshot`, { headers });
  const projects = (await snapshot.json()).projects as { id: string; path: string }[];
  const project =
    projects.find((p) => p.path === repo) ??
    (
      await (
        await page.request.post(`${url}/api/projects`, {
          headers,
          data: { source: { type: "local", path: repo } },
        })
      ).json()
    ).project;
  expect(project.id).toBeTruthy();
  const path = `/projects/${project.id}`;
  await page.goto(`${url + path}?tab=settings`);
  const calls: string[] = [];
  page.on("request", (r) => {
    if (new URL(r.url()).pathname.startsWith(`/api${path}/review`)) calls.push(r.method());
  });
  const response = page.waitForResponse(`${url}/api${path}/review-outcomes`);
  await page.getByRole("link", { name: "코드 리뷰 평가" }).click();
  expect((await response).status()).toBe(404);
  const waiting = page.getByRole("heading", { name: "조회 연결 대기" });
  await expect(waiting).toBeVisible();
  await page.screenshot({ path: info.outputPath("review-desktop.png") });
  await page.setViewportSize({ width: 375, height: 812 });
  const menu = page.getByRole("combobox", { name: "코드 리뷰 메뉴" });
  await expect(menu).toBeVisible();
  for (const width of [320, 375]) {
    await page.setViewportSize({ width, height: 812 });
    const projectMenu = page.getByRole("combobox", { name: "프로젝트 전환" });
    for (const control of [menu, projectMenu, page.getByRole("button", { name: "다시 조회" })]) {
      const box = await control.boundingBox();
      if (!box) throw new Error("Missing project review control");
      expect(box.height).toBeGreaterThanOrEqual(44);
      expect(box.x).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
    }
  }
  await menu.selectOption("daily");
  await expect(page.getByRole("button", { name: "응답 채점" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "예약 설정" })).toBeDisabled();
  expect(
    await page
      .getByRole("button", { name: "응답 채점" })
      .evaluate((button) => button.getBoundingClientRect().height),
  ).toBeGreaterThanOrEqual(44);
  const back = page.getByRole("button", { name: "평가로" });
  await expect(back).toBeEnabled();
  await back.evaluate(async (button) => {
    await Promise.allSettled(button.getAnimations().map((a) => a.finished));
  });
  await page.screenshot({ path: info.outputPath("review-mobile.png") });
  await back.click();
  const retry = page.waitForResponse(`${url}/api${path}/review-outcomes`);
  await page.getByRole("button", { name: "다시 조회" }).click();
  expect((await retry).status()).toBe(404);
  await expect(waiting).toBeVisible();
  expect(calls).toEqual(["GET", "GET"]);
});
