import { appendFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

const BEST_EFFORT_TEXT =
  "이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다.";
const ABORTING_SLOW_TEXT = "남은 프로세스가 있을 수 있다. 확인하는 법";

let server: E2eServer;

function seedBoard(snapshot: Record<string, unknown>) {
  const tmp = join(server.afStateDir, "board.seed.json");
  writeFileSync(tmp, JSON.stringify(snapshot));
  renameSync(tmp, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
}

async function openPage(page: Page, path: string) {
  await page.goto(server.launchUrl);
  if (page.url().endsWith("/setup")) {
    const skipBtn = page.getByRole("button", { name: "Skip setup" });
    if (await skipBtn.isVisible()) {
      await skipBtn.click();
    }
  }
  const origin = new URL(server.launchUrl).origin;
  await page.goto(`${origin}${path}`);
}

test.describe("M4 C23 Grade Header Badge & Best-Effort E2E", () => {
  test.beforeAll(async () => {
    server = await startE2eServer({ useAfStub: true });
  });
  test.afterAll(async () => {
    await server?.stop();
  });

  test("grade C shows header badge always, §21 once on start and after each cancel, and resets on project switch to grade A", async ({
    page,
  }) => {
    const repoC = server.repo;
    const repoA = makeTempRepo(join(server.home, "extra"));

    seedBoard({
      schema: "af-board/1",
      state_root: "/var/af/state",
      projects: [
        {
          id: "proj-e2e-c",
          path: repoC,
          kit: {
            version: "0.2.0",
            digest: "sha256-test",
            capabilities: ["run"],
            differs_from_machine: false,
          },
          board: {
            cards: [
              {
                key: "card:c-aborting",
                origin: "card:c-aborting",
                title: "늦은 정리 카드",
                provider: "claude",
                host: "e2e-host-id",
                request_id: "33333333-3333-4333-8333-333333333333",
                run: "run-abort-slow",
                card_state: "ABORTING",
              },
            ],
            runs: [
              {
                run: "run-abort-slow",
                origin: "card:c-aborting",
                desired: "aborted",
                card_state: "ABORTING",
                worktree: repoC,
                attempt: { task: "t1", n: 1 },
                cleanup: { pending: ["workers"], recovery: ["af reconcile --run run-abort-slow"] },
                lock: { held: false },
                actions: [],
                scope: { grade: "C", root: null },
              },
            ],
            requests: [],
            scope: { grade: "C", root: null },
            control: { hold: null },
          },
        },
        {
          id: "proj-e2e-a",
          path: repoA,
          kit: {
            version: "0.2.0",
            digest: "sha256-test",
            capabilities: ["run"],
            differs_from_machine: false,
          },
          board: {
            cards: [],
            runs: [],
            requests: [],
            scope: { grade: "A", root: "/sys/fs/cgroup/afdesk" },
            control: { hold: null },
          },
        },
      ],
    });

    await openPage(page, "/projects/proj-e2e-c");

    const badge = page.getByTestId("af-scope-header-badge");
    await expect(badge).toBeVisible();
    await expect(badge.getByTestId("af-header-grade")).toContainText("C");
    await expect(badge.getByTestId("af-header-containment")).toContainText("none");
    await expect(badge.getByTestId("af-header-recovery-timer")).toContainText("off");

    await expect(page.getByTestId("af-aborting-slow-notice")).toHaveCount(0);

    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-start-best-effort-notice")).toHaveText(BEST_EFFORT_TEXT);
    await page.getByTestId("af-task-title-input").fill("첫 Grade C 작업");
    await page.getByTestId("af-task-desc-input").fill("first c task");
    await page.getByTestId("af-start-dialog-submit").click();
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();

    const startNotice = page.getByTestId("af-best-effort-notice");
    await expect(startNotice).toContainText(BEST_EFFORT_TEXT);
    await page.getByTestId("af-best-effort-dismiss").click();
    await expect(startNotice).toHaveCount(0);

    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-start-best-effort-notice")).toHaveCount(0);
    await page.getByTestId("af-task-title-input").fill("둘째 Grade C 작업");
    await page.getByTestId("af-task-desc-input").fill("second c task");
    await page.getByTestId("af-start-dialog-submit").click();
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();
    await expect(page.getByTestId("af-best-effort-notice")).toHaveCount(0);

    const abortButtons = page.getByTestId("af-action-abort");
    await expect(abortButtons).toHaveCount(2);
    await abortButtons.first().click();
    await expect(page.getByTestId("af-best-effort-notice")).toContainText(BEST_EFFORT_TEXT);
    await page.getByTestId("af-best-effort-dismiss").click();

    await abortButtons.first().click();
    await expect(page.getByTestId("af-best-effort-notice")).toContainText(BEST_EFFORT_TEXT);

    await openPage(page, "/projects/proj-e2e-a");
    await expect(page.getByTestId("af-best-effort-notice")).toHaveCount(0);

    await expect(page.getByTestId("af-scope-header-badge")).toContainText("A");
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-start-best-effort-notice")).toHaveCount(0);
    await page.getByTestId("af-task-title-input").fill("Grade A 작업");
    await page.getByTestId("af-task-desc-input").fill("grade a task");
    await page.getByTestId("af-start-dialog-submit").click();
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();
    await expect(page.getByTestId("af-best-effort-notice")).toHaveCount(0);

    await page.getByTestId("af-action-abort").click();
    await expect(page.getByTestId("af-best-effort-notice")).toHaveCount(0);
  });

  test("shows remaining process check guidance when ABORTING exceeds 30s in browser clock", async ({
    page,
  }) => {
    await page.clock.install();
    const repo = server.repo;
    seedBoard({
      schema: "af-board/1",
      state_root: "/var/af/state",
      projects: [
        {
          id: "proj-e2e-slow",
          path: repo,
          kit: {
            version: "0.2.0",
            digest: "sha256-test",
            capabilities: ["run"],
            differs_from_machine: false,
          },
          board: {
            cards: [
              {
                key: "card:slow-clock",
                origin: "card:slow-clock",
                title: "장기 ABORTING 카드",
                provider: "claude",
                host: "e2e-host-id",
                request_id: "44444444-4444-4444-8444-444444444444",
                run: "run-slow-clock",
                card_state: "ABORTING",
              },
            ],
            runs: [
              {
                run: "run-slow-clock",
                origin: "card:slow-clock",
                desired: "aborted",
                card_state: "ABORTING",
                worktree: repo,
                attempt: { task: "t1", n: 1 },
                cleanup: {
                  pending: ["workers"],
                  recovery: ["af reconcile --run run-slow-clock"],
                },
                lock: { held: false },
                actions: [],
                scope: { grade: "C", root: null },
              },
            ],
            requests: [],
            scope: { grade: "C", root: null },
            control: { hold: null },
          },
        },
      ],
    });

    await openPage(page, "/projects/proj-e2e-slow");
    await expect(page.getByTestId("af-card-card:slow-clock")).toBeVisible();
    await expect(page.getByTestId("af-aborting-slow-notice")).toHaveCount(0);

    await page.clock.fastForward(31_000);
    await expect(page.getByTestId("af-aborting-slow-notice")).toContainText(ABORTING_SLOW_TEXT);
  });
});
