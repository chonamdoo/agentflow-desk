import { expect, type Page, test } from "@playwright/test";
import { openFactoryProject, startFactoryServer } from "./support/factory-server";

const FIELDS = {
  "Spot-check share of automatic merges (%)": "25",
  "Trusted authors": "octocat\nmy-teammate",
  "Daily budget (USD)": "12",
  "Per-item cap (USD)": "3",
  "Agents at once": "4",
  "PRs open at most": "5",
  "Pause after failures": "6",
  "Protected paths": "**/auth/**\ninfra/**",
  "Largest change (lines)": "700",
  "Most files changed": "30",
};
const LIMITS = {
  dailyBudgetUsd: 12,
  itemBudgetUsd: 3,
  maxConcurrentBuilds: 4,
  maxOpenPrs: 5,
  consecutiveFailureLimit: 6,
  maxReviewableLines: 700,
  maxReviewableFiles: 30,
  protectedPaths: ["**/auth/**", "infra/**"],
  trustedAuthors: ["octocat", "my-teammate"],
  specApproval: true,
};

test("every factory setting is stored by the server and comes back when reopened", async ({
  page,
}, info) => {
  const server = await startFactoryServer();
  try {
    const project = await openFactoryProject(server, page, true);
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api/projects/${project.id}`;
    const vision = await page.request.put(`${api}/vision`, {
      headers,
      data: { vision: "# Goals\n- Improve tests" },
    });
    expect(vision.status(), await vision.text()).toBe(200);

    const reopen = async () => {
      await page.goto(`${server.url}/projects/${project.id}`);
      await page.getByTestId("autonomy-mode-button").click();
      return page.getByRole("dialog");
    };
    const storedLimits = async () => {
      const res = await page.request.get(`${server.url}/api/snapshot`, { headers });
      const { projects } = await res.json();
      return projects.find((p: { id: string }) => p.id === project.id).factoryLimits;
    };

    let dialog = await reopen();
    await dialog.getByRole("button", { name: /^Software factory/ }).click();
    await dialog.getByLabel("Daily budget (USD)").fill("1");
    await dialog.getByRole("button", { name: "Switch to Software factory" }).click();
    await expect(dialog).toBeHidden();

    dialog = await reopen();
    await expect(dialog.getByLabel("Daily budget (USD)")).toHaveValue("1");
    for (const [label, value] of Object.entries(FIELDS)) {
      await dialog.getByLabel(label, { exact: true }).fill(value);
    }
    await dialog.getByRole("switch", { name: "Approve specs before building" }).click();
    const response = page.waitForResponse(
      (res) => res.url() === `${api}/autonomy` && res.request().method() === "PUT",
    );
    await dialog.getByRole("button", { name: "Save settings" }).click();
    const saved = await response;
    expect(saved.status(), await saved.text()).toBe(200);
    expect(saved.request().postDataJSON()).toEqual({
      mode: "software_factory",
      limits: LIMITS,
      tuning: { spotCheckPercent: 25 },
    });
    await expect(dialog).toBeHidden();
    expect(await storedLimits()).toEqual(LIMITS);

    for (const theme of ["light", "dark"]) {
      const settings = await page.request.patch(`${server.url}/api/settings`, {
        headers,
        data: { appearance: { theme } },
      });
      expect(settings.status()).toBe(200);
      dialog = await reopen();
      for (const [label, value] of Object.entries(FIELDS)) {
        await expect(dialog.getByLabel(label, { exact: true }), label).toHaveValue(value);
      }
      await expect(
        dialog.getByRole("switch", { name: "Approve specs before building" }),
      ).toBeChecked();
      await expect(dialog).not.toContainText(/auto-merge|deploy|learn from reviews/i);
      await page.screenshot({ path: info.outputPath(`settings-${theme}-top.png`) });
      await dialog.getByLabel("Most files changed").scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath(`settings-${theme}-bottom.png`) });
    }

    await page.setViewportSize({ width: 390, height: 844 });
    expect(await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    await page.screenshot({ path: info.outputPath("settings-dark-390.png") });

    const refused = await page.request.put(`${api}/autonomy`, {
      headers,
      data: { mode: "software_factory", limits: { ...LIMITS, maxOpenPrs: 9, allowDeploys: true } },
    });
    expect(refused.status()).toBe(400);
    expect((await refused.json()).error.message).toContain("allowDeploys");
    expect(await storedLimits()).toEqual(LIMITS);
  } finally {
    await server.stop();
  }
});

test("an automation created and run elsewhere shows in an open window", async ({ page }, info) => {
  const server = await startFactoryServer();
  try {
    const project = await openFactoryProject(server, page);
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: unknown) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), `${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    const loads: string[] = [];
    const watch = async (tab: string) => {
      const other: Page = await page.context().newPage();
      await other.goto(`${server.url}/projects/${project.id}/automations${tab}`);
      other.on("framenavigated", (frame) => loads.push(frame.url()));
      return other;
    };
    const list = await watch("");
    const runs = await watch("?tab=runs");
    await expect(list.getByTestId("automation-switches")).toBeVisible();
    await expect(runs.getByTestId("run-row")).toHaveCount(0);

    const created = await post("/automations", {
      name: "Made in another window",
      trigger: { type: "manual" },
      enabled: true,
      target: { type: "project", projectId: project.id },
      action: { type: "start_session", prompt: "Say hello." },
    });
    const row = list.getByTestId("automation-row").filter({ hasText: "Made in another window" });
    await expect(row).toHaveCount(1, { timeout: 5_000 });

    await post(`/automations/${created.id}/run`, { projectId: project.id });
    const run = runs.getByTestId("run-row");
    await expect(run).toHaveCount(1, { timeout: 5_000 });
    await expect(run).toHaveAttribute("data-status", /^(completed|failed)$/, { timeout: 30_000 });
    expect(loads).toEqual([]);
    await runs.screenshot({ path: info.outputPath("automation-run-live.png") });
  } finally {
    await server.stop();
  }
});
