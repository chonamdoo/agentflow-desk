import { execFileSync } from "node:child_process";
import { appendFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

const BEST_EFFORT_TEXT =
  "이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다.";
const ABORTING_SLOW_TEXT = "남은 프로세스가 있을 수 있다. 확인하는 법";

const hostId = "0190a1b2-c3d4-7e5f-8a9b-0000000000aa";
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

async function registerProject(page: Page, path: string, name?: string): Promise<string> {
  const response = await page.request.post(`${server.url}/api/projects`, {
    headers: { authorization: `Bearer ${server.token}` },
    data: { source: { type: "local", path }, name },
  });
  expect(response.ok(), await response.text()).toBe(true);
  return (await response.json()).project.id;
}

async function openWork(page: Page, id: string) {
  await page.goto(`${server.url}/projects/${id}?tab=work`);
}

test.describe("M4 C23 Grade Header Badge & Best-Effort E2E", () => {
  test.beforeEach(async ({ page }) => {
    server = await startE2eServer({
      useAfStub: true,
      env: (_, env) => ({ ...env, AF_STUB_HOST_ID: hostId }),
    });
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers: { authorization: `Bearer ${server.token}` },
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);
    await page.goto(server.launchUrl);
  });
  test.afterEach(async () => {
    await server?.stop();
  });

  test("long project and repository names keep header actions reachable", async ({ page }) => {
    const repoName = "project-materials-and-implementation-evidence-".repeat(2);
    execFileSync("git", ["remote", "add", "origin", `https://github.com/example/${repoName}.git`], {
      cwd: server.repo,
    });
    const name = "글쓰기와 행사 준비, 개발 작업을 함께 관리하는 프로젝트의 아주 긴 이름".repeat(2);
    const id = await registerProject(page, server.repo, name);
    const header = page.locator('[data-slot="page-header"]');
    const settings = header.getByTestId("project-settings-btn");
    const pause = header.getByTestId("af-hold-button-pause");
    const stop = header.getByTestId("af-hold-button-cancel-trigger");
    const start = header.locator(`a[href="/projects/${id}/new"]`);
    for (const [language, theme] of [
      ["ko", "light"],
      ["en", "dark"],
      ["ko", "dark"],
      ["en", "light"],
    ]) {
      const response = await page.request.patch(`${server.url}/api/settings`, {
        headers: { authorization: `Bearer ${server.token}` },
        data: { appearance: { language, theme } },
      });
      expect(response.ok(), await response.text()).toBe(true);
      await page.goto(`${server.url}/projects/${id}`);
      await expect(header.getByRole("heading")).toHaveText(name);
      await expect(start).toHaveText(language === "ko" ? "새 작업 시작" : "New task");
      await expect(pause).toHaveText(language === "ko" ? "자동 작업 잠금" : "Pause automation");
      await expect(stop).toHaveText(language === "ko" ? "작업 끝내기 · 잠금" : "Stop and lock");
      const html = page.locator("html");
      if ((await html.evaluate((el) => el.classList.contains("dark"))) !== (theme === "dark")) {
        await (await openSidebarActions(page))
          .getByRole("button", {
            name:
              language === "ko"
                ? theme === "dark"
                  ? "다크 테마"
                  : "라이트 테마"
                : theme === "dark"
                  ? "Dark theme"
                  : "Light theme",
            exact: true,
          })
          .click();
      }
      await expect
        .poll(() => html.evaluate((el) => el.classList.contains("dark")))
        .toBe(theme === "dark");
      await page.evaluate(() => document.fonts.ready);
      for (const width of [360, 390, 768, 1024, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        const repository = header.getByTestId("project-github-repo");
        await expect(repository).toContainText(repoName);
        for (const label of [header.getByRole("heading"), repository]) {
          await expect(label).toBeInViewport({ ratio: 1 });
          expect(
            await label.evaluate(
              (el) => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight,
            ),
          ).toBe(true);
        }
        for (const action of [pause, stop, settings, start]) {
          await expect(action).toBeInViewport({ ratio: 1 });
          await action.click({ trial: true });
        }
        expect(await header.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
        await page.screenshot({
          path: test.info().outputPath(`header-${language}-${theme}-${width}.png`),
        });
      }
    }
  });

  test("grade C shows header badge always, §21 once on start and after each cancel, and resets on project switch to grade A", async ({
    page,
  }) => {
    const repoC = server.repo;
    const repoA = makeTempRepo(join(server.home, "extra"));
    const projectC = await registerProject(page, repoC);
    const projectA = await registerProject(page, repoA);

    seedBoard({
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: projectC,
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
                host: hostId,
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
          id: projectA,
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

    await openWork(page, projectC);

    const badge = page.getByTestId("af-scope-header-badge");
    await expect(badge).toBeVisible();
    await expect(badge.getByTestId("af-header-grade")).toHaveAttribute("data-grade", "C");
    const check = page.getByRole("button", { name: "격리 상태 확인", exact: true });
    await expect(badge.getByTestId("af-header-recovery-timer")).toHaveText("복구 타이머: 미확인");
    await check.click();
    await expect(badge.getByTestId("af-header-containment")).toHaveAttribute(
      "data-containment",
      "none",
    );
    await expect(badge.getByTestId("af-header-recovery-timer")).toHaveAttribute(
      "data-recovery-timer",
      "false",
    );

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
    for (const remaining of [1, 0]) {
      const [cancel] = await Promise.all([
        page.waitForResponse((response) => response.url().endsWith("/api/af/abort-run")),
        abortButtons.first().click(),
      ]);
      expect(cancel.ok(), await cancel.text()).toBe(true);
      await expect(startNotice).toContainText(BEST_EFFORT_TEXT);
      await expect(abortButtons).toHaveCount(remaining);
      if (remaining) await page.getByTestId("af-best-effort-dismiss").click();
    }

    await openWork(page, projectA);
    await expect(page.getByTestId("af-best-effort-notice")).toHaveCount(0);

    await expect(badge.getByTestId("af-header-grade")).toHaveAttribute("data-grade", "A");
    await expect(badge.getByTestId("af-header-containment")).toHaveText("격리 방식: 미확인");
    await check.click();
    await expect(badge.getByTestId("af-header-containment")).toHaveAttribute(
      "data-containment",
      "landlock",
    );
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-start-best-effort-notice")).toHaveCount(0);
    await page.getByTestId("af-task-title-input").fill("Grade A 작업");
    await page.getByTestId("af-task-desc-input").fill("grade a task");
    await page.getByTestId("af-start-dialog-submit").click();
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();
    await expect(page.getByTestId("af-best-effort-notice")).toHaveCount(0);

    const [cancelA] = await Promise.all([
      page.waitForResponse((response) => response.url().endsWith("/api/af/abort-run")),
      page.getByTestId("af-action-abort").click(),
    ]);
    expect(cancelA.ok(), await cancelA.text()).toBe(true);
    await expect(abortButtons).toHaveCount(0);
    await expect(page.getByTestId("af-best-effort-notice")).toHaveCount(0);
  });

  test("shows remaining process check guidance when ABORTING exceeds 30s in browser clock", async ({
    page,
  }) => {
    await page.clock.install();
    const repo = server.repo;
    const projectId = await registerProject(page, repo);
    seedBoard({
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: projectId,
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
                host: hostId,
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

    await openWork(page, projectId);
    await expect(page.getByTestId("af-card-card:slow-clock")).toBeVisible();
    await expect(page.getByTestId("af-aborting-slow-notice")).toHaveCount(0);

    await page.clock.fastForward(31_000);
    await expect(page.getByTestId("af-aborting-slow-notice")).toContainText(ABORTING_SLOW_TEXT);
  });
});
