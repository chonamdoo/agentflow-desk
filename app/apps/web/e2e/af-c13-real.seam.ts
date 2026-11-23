import { AfOperationResult, AfStartReceipt, Snapshot } from "@codeden/contracts";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { startAfSeamServer } from "./support/af-seam";

let server: Awaited<ReturnType<typeof startAfSeamServer>>;

test.beforeAll(async () => {
  server = await startAfSeamServer();
});

test.afterAll(async () => {
  await server?.stop();
});

async function clickOperation(page: Page, op: string, button: Locator) {
  const [response] = await Promise.all([
    page.waitForResponse(
      (res) => new URL(res.url()).pathname === `/api/af/${op}` && res.request().method() === "POST",
    ),
    button.click(),
  ]);
  expect(response.ok(), await response.text()).toBe(true);
  const result = AfOperationResult.parse(await response.json());
  expect(result, result.stderr || result.stdout).toMatchObject({ code: 0, timedOut: false });
  return result;
}

async function startCard(page: Page, title: string) {
  await page.getByTestId("af-action-new-task").click();
  await page.getByTestId("af-task-title-input").fill(title);
  await page.getByTestId("af-task-desc-input").fill("Exercise Desk lifecycle against real AF");
  const { origin, run } = AfStartReceipt.parse(
    await clickOperation(page, "start", page.getByTestId("af-start-dialog-submit")),
  );
  const card = page.getByTestId(`af-card-${origin}`);
  await expect(card).toContainText(title);
  await expect(card.getByTestId(`af-card-select-run-${run}`)).toBeVisible();
  return { origin, run, card, state: card.getByTestId("af-card-state") };
}

test("C13 lifecycle through the browser and real AF", async ({ page }) => {
  await page.goto(server.launchUrl);
  if (page.url().endsWith("/setup")) {
    await page.getByRole("button", { name: "Skip setup" }).click();
  }
  const projectUrl = new URL(`/projects/${server.project.id}`, server.url).href;
  await page.goto(projectUrl);
  const response = await page.request.get(`${server.url}/api/snapshot`, {
    headers: { authorization: `Bearer ${server.token}` },
  });
  await expect(response).toBeOK();
  const snapshot = Snapshot.parse(await response.json());
  expect(snapshot.runner.providers.map((provider) => provider.id)).toEqual(["fake"]);
  await expect(page.getByTestId("af-action-new-task")).toBeVisible();

  await test.step("start and cancel a run", async () => {
    const { origin, run, card, state } = await startCard(page, "C13 cancel");
    await expect(state).toHaveText(/^(IDLE|NEEDS_YOU|WORKING)$/);
    await clickOperation(page, "abort", card.getByTestId("af-action-abort"));
    await expect(state).toHaveText("CANCELLED");
    expect((await server.readBoard()).cards).toContainEqual(
      expect.objectContaining({ key: origin, run, card_state: "CANCELLED" }),
    );
  });

  const active = await test.step("pause and resume a run", async () => {
    const active = await startCard(page, "C13 pause and hold");
    const { run, card, state } = active;
    const pause = card.getByTestId("af-action-pause");
    await expect(pause).toBeVisible();
    const beforePause = (await server.readBoard()).runs.find((row) => row.run === run);
    expect(beforePause).toMatchObject({ desired: "live", attempt: { n: expect.any(Number) } });
    await clickOperation(page, "pause", pause);
    await expect(state).toHaveText("PAUSED");
    expect((await server.readBoard()).runs).toContainEqual(
      expect.objectContaining({ run, desired: "paused" }),
    );
    await clickOperation(page, "resume", card.getByTestId("af-action-resume"));
    await expect(pause).toBeVisible();
    expect((await server.readBoard()).runs).toContainEqual(
      expect.objectContaining({
        run,
        desired: "live",
        attempt: expect.objectContaining({ n: (beforePause?.attempt?.n ?? 0) + 1 }),
      }),
    );
    return active;
  });

  await test.step("hold and clear the repository", async () => {
    await clickOperation(page, "hold", page.getByTestId("af-hold-button-pause"));
    const banner = page.getByTestId("af-hold-banner");
    await expect(banner).toContainText("저장소 보류 중 (일시정지)");
    expect((await server.readBoard()).control.hold).toMatchObject({
      mode: "pause",
      scope: "repo",
      drained: true,
    });
    await expect(active.state).toHaveText("PAUSED");
    await clickOperation(page, "hold", page.getByTestId("af-hold-clear"));
    await expect(banner).toHaveCount(0);
    const board = await server.readBoard();
    expect(board.control.hold).toBeNull();
    expect(board.runs).toContainEqual(
      expect.objectContaining({ run: active.run, desired: "live" }),
    );
  });
});
