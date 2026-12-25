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
  const originalViewport = page.viewportSize();
  await page.setViewportSize({ width: 320, height: 812 });
  const permissionsSeg = page
    .locator(".set-option", { has: page.locator(".set-label", { hasText: /^Permissions$/ }) })
    .locator(".seg");
  await expect(permissionsSeg).toBeVisible();
  const permissionsLayout = await permissionsSeg.evaluate(async (seg) => {
    await document.fonts.ready;
    await new Promise<void>((done) =>
      requestAnimationFrame(() => requestAnimationFrame(() => done())),
    );
    let card = seg.parentElement;
    while (card && getComputedStyle(card).overflowX !== "hidden") card = card.parentElement;
    const buttons = [...seg.querySelectorAll<HTMLElement>(":scope > button")];
    return {
      innerWidth: window.innerWidth,
      cardRight: card ? card.getBoundingClientRect().right : null,
      buttonRights: buttons.map((b) => b.getBoundingClientRect().right),
    };
  });
  expect(permissionsLayout.innerWidth).toBe(320);
  const lastRight = permissionsLayout.buttonRights.at(-1);
  if (permissionsLayout.cardRight === null || lastRight === undefined) {
    throw new Error("Missing Permissions segmented control or card");
  }
  for (const right of permissionsLayout.buttonRights) {
    expect(right).toBeLessThanOrEqual(320);
  }
  expect(lastRight).toBeLessThanOrEqual(permissionsLayout.cardRight);
  if (originalViewport) await page.setViewportSize(originalViewport);
  const calls: string[] = [];
  page.on("request", (r) => {
    if (new URL(r.url()).pathname.startsWith(`/api${path}/review`)) calls.push(r.method());
  });
  const response = page.waitForResponse(`${url}/api${path}/review-outcomes`);
  await page.getByRole("link", { name: "코드 리뷰 평가" }).click();
  const first = await response;
  expect(first.status()).toBe(404);
  expect(await first.text()).toContain("review_not_connected");
  const waiting = page.getByRole("heading", { name: "연결된 평가 결과 없음" });
  await expect(waiting).toBeVisible();
  await expect(page.getByRole("heading", { name: "조회 연결 대기" })).toHaveCount(0);
  const expectReadOnly = async () => {
    for (const name of ["판정 저장", "응답 채점", "예약 설정", "평가 세트 생성"]) {
      await expect(page.getByRole("button", { name })).toHaveCount(0);
      await expect(page.getByText(name, { exact: true })).toHaveCount(0);
    }
    await expect(page.getByText("연결 대기", { exact: true })).toHaveCount(0);
    await expect(page.getByRole("radio")).toHaveCount(0);
  };
  await expectReadOnly();
  await page.screenshot({ path: info.outputPath("review-desktop.png") });
  const resize = async (width: number) => {
    await page.setViewportSize({ width, height: 812 });
    const innerWidth = await page.evaluate(async () => {
      await document.fonts.ready;
      await new Promise<void>((done) =>
        requestAnimationFrame(() => requestAnimationFrame(() => done())),
      );
      return window.innerWidth;
    });
    expect(innerWidth).toBe(width);
    return innerWidth;
  };
  await resize(375);
  const menu = page.getByRole("combobox", { name: "코드 리뷰 메뉴" });
  await expect(menu).toBeVisible();
  for (const [step, width] of [320, 375, 320, 375].entries()) {
    const innerWidth = await resize(width);
    const projectMenu = page.getByRole("combobox", { name: "프로젝트 전환" });
    const measured: { innerWidth: number; left: number; right: number; height: number }[] = [];
    for (const control of [menu, projectMenu, page.getByRole("button", { name: "다시 조회" })]) {
      const box = await control.boundingBox();
      if (!box) throw new Error("Missing project review control");
      measured.push({ innerWidth, left: box.x, right: box.x + box.width, height: box.height });
    }
    await info.attach(`review-layout-${step + 1}-${width}.json`, {
      body: JSON.stringify(measured),
      contentType: "application/json",
    });
    for (const { left, right, height } of measured) {
      expect(height).toBeGreaterThanOrEqual(44);
      expect(left).toBeGreaterThanOrEqual(0);
      expect(right).toBeLessThanOrEqual(width);
    }
  }
  for (const view of ["candidates", "editor", "models"]) {
    await menu.selectOption(view);
    await expect(waiting).toBeVisible();
    await expectReadOnly();
  }
  await menu.selectOption("daily");
  await expect(page.getByRole("heading", { level: 1, name: "일일 집계" })).toBeVisible();
  await expectReadOnly();
  const back = page.getByRole("button", { name: "평가로" });
  await expect(back).toBeEnabled();
  for (const width of [320, 375]) {
    await resize(width);
    for (const control of [menu, back]) {
      const box = await control.boundingBox();
      if (!box) throw new Error("Missing project review control");
      expect(box.height).toBeGreaterThanOrEqual(44);
      expect(box.x).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
    }
    const height = await back.evaluate((button) => button.getBoundingClientRect().height);
    expect(height).toBeGreaterThanOrEqual(44);
  }
  await back.evaluate(async (button) => {
    await Promise.allSettled(button.getAnimations().map((a) => a.finished));
  });
  await page.screenshot({ path: info.outputPath("review-mobile.png") });
  await back.click();
  const retry = page.waitForResponse(`${url}/api${path}/review-outcomes`);
  await page.getByRole("button", { name: "다시 조회" }).click();
  expect((await retry).status()).toBe(404);
  await expect(waiting).toBeVisible();
  await expectReadOnly();
  expect(calls).toEqual(["GET", "GET"]);
});
