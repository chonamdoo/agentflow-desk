import { expect, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";
import type { E2eServer } from "./support/server";

let server: E2eServer;

test.beforeAll(async () => {
  server = await startFactoryServer();
});

test.afterAll(async () => {
  await server?.stop();
});

test("switch a GitHub project to the software factory with a vision and limits; the pipelines show", async ({
  page,
}, info) => {
  const project = await openFactoryProject(server, page, true);
  const base = server.url;
  await page.goto(`${base}/projects/${project.id}`);

  await test.step("the software factory is experimental and lists what is missing", async () => {
    await page.getByTestId("autonomy-mode-button").click();
    const dialog = page.getByRole("dialog");
    const factory = dialog.getByRole("button", { name: /^Software factory/ });
    await expect(factory).toContainText("experimental");
    await factory.click();
    const reqs = dialog.getByTestId("mode-requirements");
    await expect(reqs.locator("li[data-ok=true]")).toContainText("A GitHub project");
    await expect(reqs.locator("li[data-ok=false]")).toHaveCount(2);
    await expect(dialog.getByRole("button", { name: "Switch to Software factory" })).toBeDisabled();
    await dialog.getByRole("link", { name: "Write the vision →" }).click();
  });

  await test.step("the vision editor previews protected areas entered into an empty file", async () => {
    await expect(page).toHaveURL(/\/vision$/);
    await expect(page.getByText("No vision file yet")).toBeVisible();
    const create = page.getByRole("button", { name: "Create vision file" });
    await expect(create).toBeDisabled();
    await expect(page.getByTestId("protected-globs")).toContainText("No paths");
    await expect(page.getByTestId("protected-topics")).toHaveCount(0);
    const editor = page.getByTestId("vision-editor").getByRole("textbox");
    await expect(editor).toBeEditable();
    await editor.click();
    const lines = [
      "## Goals",
      "- Improve tests",
      "## Protected areas",
      "- **/auth/**",
      "- payments",
    ];
    await page.keyboard.insertText(lines.join("\n"));
    await expect(page.getByTestId("protected-globs")).toContainText("**/auth/**");
    await expect(page.getByTestId("protected-topics")).toContainText("payments");
    await expect(create).toBeEnabled();
    await create.click();
    await page.getByRole("button", { name: "Save to file" }).click();
    await expect(page.getByText("Vision saved")).toBeVisible();
    await expect(page.getByText("No vision file yet")).toHaveCount(0);
    for (const theme of ["light", "dark"]) {
      const settings = await page.request.patch(`${base}/api/settings`, {
        headers: { authorization: `Bearer ${server.token}` },
        data: { appearance: { theme } },
      });
      expect(settings.status()).toBe(200);
      await page.reload();
      await expect
        .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
        .toBe(theme === "dark");
      await expect.poll(() => editor.locator(".cm-line").allTextContents()).toEqual(lines);
      await page.screenshot({ path: info.outputPath(`vision-${theme}.png`) });
    }
    await expect.poll(() => editor.locator(".cm-line").allTextContents()).toEqual(lines);
    await expect(page.getByTestId("protected-globs")).toContainText("**/auth/**");
    await expect(page.getByTestId("protected-topics")).toContainText("payments");
  });

  await test.step("with a daily budget the switch goes through", async () => {
    await page.goto(`${base}/projects/${project.id}`);
    await page.getByTestId("autonomy-mode-button").click();
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("button", { name: /^Software factory/ }).click();
    await dialog.getByLabel("Daily budget (USD)").fill("5");
    await dialog.getByLabel("Agents at once").fill("2");
    await dialog.getByRole("switch", { name: "Approve specs before building" }).click();
    await expect(dialog.getByTestId("mode-requirements").locator("li[data-ok=false]")).toHaveCount(
      0,
    );
    const saved = page.waitForResponse(
      (res) =>
        res.url() === `${base}/api/projects/${project.id}/autonomy` &&
        res.request().method() === "PUT",
    );
    await dialog.getByRole("button", { name: "Switch to Software factory" }).click();
    const response = await saved;
    expect(response.request().postDataJSON().limits).toMatchObject({
      dailyBudgetUsd: 5,
      maxConcurrentBuilds: 2,
      specApproval: true,
    });
    expect(response.status(), await response.text()).toBe(200);
    expect(await response.json()).toMatchObject({
      projectId: project.id,
      mode: "software_factory",
    });
    await expect(page.getByText("is now in Software factory mode")).toBeVisible();

    const status = await page.request.get(`${base}/api/projects/${project.id}/factory`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect((await status.json()).loop.loop.limits).toMatchObject({ specApproval: true });
    await page.reload();
    await page.getByTestId("autonomy-mode-button").click();
    await expect(
      page.getByRole("switch", { name: "Approve specs before building" }),
    ).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("Escape");
  });

  await test.step("the factory panel shows the pipelines, the loop, its limits and controls", async () => {
    await page.goto(`${base}/projects/${project.id}?tab=work`);
    const panel = page.getByTestId("factory-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId("factory-loop-state")).toHaveText(
      /^Loop (idle|building|verifying|paused|discovering)$/,
    );
    await expect(panel.getByTestId("pipeline-diagram")).toBeVisible();
    await expect(panel.getByTestId("pipeline-diagram")).toContainText("Reproduce");
    await expect(panel).toContainText("$0.00 / $5.00");
    await expect(panel).toContainText("0 / 2");
    await expect(page.getByTestId("autonomy-mode-button")).toContainText("Software factory");
    await expect(panel.getByRole("button", { name: "Kill switch" })).toBeVisible();
  });

  await test.step("the project kill switch asks first, then stops the loop", async () => {
    const panel = page.getByTestId("factory-panel");
    await panel.getByRole("button", { name: "Kill switch" }).click();
    // Two ways to stop: finishing current work first (offered first), or Stop now.
    await expect(page.getByRole("menuitem").first()).toContainText(
      "Finish current work, then stop",
    );
    await page.getByRole("menuitem", { name: /Stop now/ }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Stop everything" }).click();
    await expect(panel.getByTestId("factory-loop-state")).toHaveText("Loop stopped");
    await panel.getByRole("button", { name: "Release kill switch" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Release" }).click();
    await expect(panel.getByRole("button", { name: "Kill switch" })).toBeVisible();
  });

  const reset = await page.request.put(`${base}/api/projects/${project.id}/autonomy`, {
    headers: { authorization: `Bearer ${server.token}` },
    data: { mode: "assisted" },
  });
  expect(reset.ok(), await reset.text()).toBe(true);
});
