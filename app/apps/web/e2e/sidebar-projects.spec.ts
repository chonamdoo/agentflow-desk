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
    const expand = projects.getByRole("button", { name: /23/ });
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
    await active.click();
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
