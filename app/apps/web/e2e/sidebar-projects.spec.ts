import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("sidebar keeps the active project, filters pinned rows and restores the oldest conversation", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    const post = async (path: string, data: unknown) => {
      const response = await page.request.post(`${server.url}/api${path}`, {
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path}: ${response.status()}`).toBe(true);
      return response.json();
    };
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await post("/setup/complete", {});
    const ids: string[] = [];
    for (let i = 1; i <= 24; i++) {
      const path = join(server.userHome, `atlas-${i}`);
      mkdirSync(path);
      const { project } = await post("/projects", { source: { type: "local", path } });
      ids.push(project.id);
    }
    const projectId = ids[23];
    for (let i = 1; i <= 40; i++) {
      const created = await post("/sessions", {
        projectId,
        role: "agent",
        provider: "claude",
        purpose: `Archive ${i}`,
        workKey: `task:sidebar-${i}`,
      });
      expect(created.status).toBe("started");
    }
    const pin = await page.request.patch(`${server.url}/api/projects/${ids[0]}`, {
      headers: { authorization: `Bearer ${server.token}` },
      data: { pinned: true },
    });
    expect(pin.ok()).toBe(true);
    await page.goto(`${server.url}/projects/${projectId}/new`);
    const sidebar = page.getByTestId("app-sidebar");
    const rows = sidebar.locator("[data-project-id]");
    const pinned = sidebar.getByRole("region", { name: /^(Pinned projects|고정된 프로젝트)$/ });
    const active = sidebar.getByTestId(`sidebar-project-toggle-${projectId}`);
    await expect(pinned).toBeVisible();
    await expect(rows).toHaveCount(6);
    await expect(active).toBeVisible();
    const projects = sidebar.getByRole("region", { name: /^(Projects|프로젝트)$/ });
    await expect(projects.getByRole("button", { name: /^Reorder / })).toHaveCount(0);
    const expand = projects.getByRole("button", {
      name: /^(View all 23 projects|전체 23개 보기)$/,
    });
    await expand.click();
    await expect(rows).toHaveCount(24);
    await expect(projects.getByRole("button", { name: "Reorder atlas-24" })).toHaveCount(1);
    const search = sidebar.getByRole("searchbox");
    await search.fill("not-found");
    await expect(pinned).toHaveCount(0);
    await expect(rows).toHaveCount(0);
    await expect(projects).toContainText("· 0");
    await search.fill(" ATLAS-24 ");
    await expect(rows).toHaveCount(1);
    await expect(projects).toContainText("· 1");
    await search.clear();
    await expect(rows).toHaveCount(24);
    await expect(active).toHaveAttribute("aria-expanded", "true");
    const tasks = sidebar.getByTestId(`sidebar-project-tasks-${projectId}`);
    await expect(tasks.getByRole("link")).toHaveCount(40);
    await tasks.hover();
    await page.mouse.wheel(0, 2000);
    await expect.poll(() => tasks.evaluate((el) => el.scrollTop)).toBe(1260);
    await active.click();
    await expect(tasks).toHaveCount(0);
    await active.click();
    await expect.poll(() => tasks.evaluate((el) => el.scrollTop)).toBe(1260);
    await expect(tasks.getByRole("link", { name: "Archive 1", exact: true })).toBeInViewport();
  } finally {
    await server.stop();
  }
});

test.describe("project rail on touch screens", () => {
  test.use({ hasTouch: true });

  test("keeps project names readable and separates add, task, delete and menu targets", async ({
    page,
  }, testInfo) => {
    const server = await startE2eServer({ useAfStub: true });
    try {
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(server.launchUrl);
      const headers = { authorization: `Bearer ${server.token}` };
      const setup = await page.request.post(`${server.url}/api/setup/complete`, {
        headers,
        data: {},
      });
      expect(setup.ok()).toBe(true);
      const name = "예산 관리 서비스";
      const path = join(server.userHome, name);
      mkdirSync(path);
      const created = await page.request.post(`${server.url}/api/projects`, {
        headers,
        data: { source: { type: "local", path } },
      });
      expect(created.ok()).toBe(true);
      const { project } = await created.json();
      await page.goto(server.url);
      const sidebar = page.getByTestId("app-sidebar");
      const add = sidebar.getByRole("button", { name: /^(Add project|프로젝트 추가)$/ });
      const title = sidebar.getByTitle(name, { exact: true });
      const task = sidebar.getByTestId(`sidebar-project-new-task-${project.id}`);
      const remove = sidebar.getByTestId(`sidebar-project-delete-${project.id}`);
      const more = sidebar.getByRole("button", { name: `${name} actions` });
      for (const width of [1280, 360]) {
        if (width === 360) {
          await page.setViewportSize({ width, height: 800 });
          await page.getByTestId("mobile-nav-button").click();
        }
        await expect(title).toBeVisible();
        await add.scrollIntoViewIfNeeded();
        await page.evaluate(() => document.fonts.ready);
        await sidebar.screenshot({
          path: testInfo.outputPath(`rail-${width}.png`),
          animations: "disabled",
        });
        const label = await title.evaluate((element) => ({
          width: element.clientWidth,
          content: element.scrollWidth,
        }));
        expect(label.width).toBeGreaterThanOrEqual(label.content);
        const header = await add.evaluate((button) => {
          const bounds = button.getBoundingClientRect();
          const parent = button.parentElement?.getBoundingClientRect();
          if (!parent) return false;
          return bounds.top >= parent.top && bounds.bottom <= parent.bottom;
        });
        expect(header).toBe(true);
        for (const button of [add, task, remove, more]) {
          await button.scrollIntoViewIfNeeded();
          await expect(button).toBeInViewport({ ratio: 1 });
          const target = await button.evaluate((element) => {
            const { x, y, width, height } = element.getBoundingClientRect();
            const hit = document.elementFromPoint(x + width / 2, y + height / 2);
            return { width, height, reachable: element.contains(hit) };
          });
          expect(target.width).toBeGreaterThanOrEqual(44);
          expect(target.height).toBeGreaterThanOrEqual(44);
          expect(target.reachable).toBe(true);
        }
        if (width === 1280) {
          const link = sidebar.getByRole("link", { name });
          await task.focus();
          await page.keyboard.press("Shift+Tab");
          await expect(link).toBeFocused();
          const row = link.locator("..");
          await expect(row).toHaveCSS("outline-style", "solid");
          await page.keyboard.press("Tab");
          await expect(task).toBeFocused();
          await link.tap();
          await expect(page).toHaveURL(`${server.url}/projects/${project.id}`);
          await expect(link).toHaveCSS("outline-style", "none");
          await expect(row).toHaveCSS("outline-style", "none");
        }
        await more.tap();
        await expect(page.getByRole("menuitem", { name: "프로젝트 삭제" })).toBeVisible();
        await page.keyboard.press("Escape");
        await add.tap();
        await expect(
          page.getByRole("dialog", { name: /Add a project|프로젝트 추가/ }),
        ).toBeVisible();
        await page.keyboard.press("Escape");
      }
    } finally {
      await server.stop();
    }
  });
});
