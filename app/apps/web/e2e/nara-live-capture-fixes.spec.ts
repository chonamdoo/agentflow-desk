import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function api<T>(
  server: E2eServer,
  page: Page,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

test("mobile project header omits duplicate menu, drawer uses 2x2 filters, and inbox uses Korean labels", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete");
    await api(server, page, "PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });

    const createdProject = await api<{ project: { id: string } }>(
      server,
      page,
      "POST",
      "/projects",
      {
        source: { type: "local", path: server.repo },
      },
    );
    const projectId = createdProject.project.id;

    await api(server, page, "POST", "/sessions", {
      projectId,
      role: "pm",
      provider: "fake",
      purpose: "운동 저장할 때 앱이 죽음",
    });

    await page.goto(`${server.url}/projects/${projectId}`);
    await expect(page.getByTestId("mobile-back-button")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);

    await page.goto(`${server.url}/inbox`);
    await expect(page.getByRole("heading", { name: "확인" })).toBeVisible();
    await page.getByTestId("mobile-nav-button").click();

    const drawer = page.getByTestId("mobile-nav");
    await expect(drawer).toBeVisible();
    await expect(drawer.getByTestId("sidebar-filter-toggle")).toHaveCount(0);

    const gridCols = await drawer
      .getByTestId("sidebar-status-filter")
      .locator("> div")
      .evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length);
    expect(gridCols).toBe(2);
  } finally {
    await server.stop();
  }
});
