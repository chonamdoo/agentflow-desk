import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("automation precheck validates args and triage report deduplicates issue work", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    const createdProject = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(createdProject.ok()).toBe(true);
    const { project } = (await createdProject.json()) as { project: { id: string } };

    const validPrecheck = await page.request.post(
      `${server.url}/api/automations/precheck/validate-args`,
      {
        headers,
        data: { trigger: { type: "cron", expression: "0 9 * * 1-5" } },
      },
    );
    expect(validPrecheck.status()).toBe(200);
    expect(await validPrecheck.json()).toEqual({ ok: true });

    const invalidPrecheck = await page.request.post(
      `${server.url}/api/automations/precheck/validate-args`,
      {
        headers,
        data: { runAt: "2026-02-31T25:99:00Z" },
      },
    );
    expect(invalidPrecheck.status()).toBe(400);
    expect((await invalidPrecheck.json()).error?.code).toBe("invalid_datetime");

    const precheckCalls: number[] = [];
    page.on("response", (res) => {
      const { pathname } = new URL(res.url());
      if (pathname === "/api/automations/precheck/validate-args") {
        precheckCalls.push(res.status());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/automations/new`);
    await page.getByRole("textbox", { name: "이름", exact: true }).fill("E2E Precheck Automation");
    const promptEditor = page.locator('[contenteditable="true"]').first();
    await promptEditor.click();
    await page.keyboard.type("Run deterministic check.");
    const precheckResponsePromise = page.waitForResponse(
      (res) =>
        new URL(res.url()).pathname === "/api/automations/precheck/validate-args" &&
        res.request().method() === "POST",
    );
    await page.getByRole("button", { name: "저장", exact: true }).click();
    const precheckResponse = await precheckResponsePromise;
    expect(precheckResponse.status()).toBe(200);

    await expect(page).toHaveURL(new RegExp(`/projects/${project.id}/automations/(?!new$)[^/]+$`));
    expect(precheckCalls).toContain(200);

    const submitTriage = async () => {
      const triageTrigger = page.getByTestId("automation-triage-report-trigger");
      await expect(triageTrigger).toBeVisible();
      await triageTrigger.click();
      await page.getByTestId("triage-issue-number-input").fill("42");
      await page.getByTestId("triage-summary-input").fill("Ready for inbox review");
      const triageResponsePromise = page.waitForResponse(
        (res) =>
          new URL(res.url()).pathname === "/api/automations/triage/report" &&
          res.request().method() === "POST",
      );
      await page.getByTestId("triage-report-submit").click();
      const triageResponse = await triageResponsePromise;
      expect(triageResponse.status()).toBe(200);
      await expect(page.getByTestId("automation-triage-report-dialog")).toHaveCount(0);
      return (await triageResponse.json()) as {
        status: string;
        workKey: string;
        item: { id: string };
      };
    };

    const first = await submitTriage();
    expect(first.status).toBe("inbox");
    expect(first.workKey).toBeTruthy();
    expect(first.item.id).toBeTruthy();

    const second = await submitTriage();
    expect(second.status).toBe("inbox");
    expect(second.workKey).toBe(first.workKey);
    expect(second.item.id).toBe(first.item.id);
  } finally {
    await server.stop();
  }
});
