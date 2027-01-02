import { appendFileSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import {
  addWorktree,
  api,
  createSession,
  measureMatrix,
  openProject,
  sessionOf,
  startWorkAssistServer,
  stopWorkAssistServer,
  WIDE,
  type WorkAssistServer,
  waitForReply,
} from "./support/work-assist";

const LONG_DIR =
  "docs/a-very-long-shared-workspace-directory-for-overlap-measurement/second-level-segment-that-is-also-long";
const LONG_PATHS = [1, 2, 3].map(
  (n) => `${LONG_DIR}/overlapping-notes-file-with-a-deliberately-long-name-${n}.md`,
);

let server: WorkAssistServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startWorkAssistServer();
});

test.afterAll(async () => {
  await stopWorkAssistServer(server);
});

async function expectTranscriptUsable(page: Page) {
  const transcript = page.getByTestId("transcript-scroll");
  const box = await transcript.boundingBox();
  console.log(`[measure] transcript-height ${page.viewportSize()?.width} ${box?.height}`);
  expect(box?.height ?? 0).toBeGreaterThan(0);
  await expect(transcript.getByText("WORK_ASSIST_REPLY").first()).toBeInViewport();
}

test("phone account toggle, worktree overlap notice and risk briefing on the real server", async ({
  page,
}, testInfo) => {
  test.setTimeout(300_000);
  const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
  mkdirSync(evidenceDir, { recursive: true });
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));
  const projectId = await openProject(page, server);

  const toggle = page.getByTestId("mobile-account-management-toggle");
  const storedAllowance = async () =>
    (await api(page, server, "GET", "/settings")).mobile.allowAccountManagement;
  await page.goto(`${server.url}/settings/providers`);
  await expect(toggle).toBeEnabled();
  await expect(toggle).not.toBeChecked();
  expect(await storedAllowance()).toBe(false);
  await toggle.click();
  await expect(toggle).toBeChecked();
  await expect.poll(storedAllowance).toBe(true);
  await page.reload();
  await expect(toggle).toBeChecked();
  await measureMatrix(
    page,
    server,
    "account-management",
    async () => {
      await page.goto(`${server.url}/settings/providers`);
      await expect(toggle).toBeChecked();
      return toggle.locator("xpath=ancestor::*[.//text()[contains(., '모바일에서')]][1]");
    },
    evidenceDir,
  );
  await page.evaluate(() => {
    document.body.dataset.kept = "yes";
  });
  for (const allowed of [false, true, false]) {
    await api(page, server, "PATCH", "/settings", {
      mobile: { allowAccountManagement: allowed },
    });
    await expect(toggle).toBeChecked({ checked: allowed });
  }
  await expect(page.locator("body")).toHaveAttribute("data-kept", "yes");

  await page.setViewportSize(WIDE);
  const sessions: string[] = [];
  for (const name of ["a", "b", "c", "d"]) {
    const cwd = addWorktree(server, `work-assist-${name}`);
    const id = await createSession(page, server, projectId, `change ${name}`, cwd);
    await waitForReply(page, server, id);
    expect((await sessionOf(page, server, id)).cwd).toBe(cwd);
    for (const path of LONG_PATHS) {
      mkdirSync(dirname(join(cwd, path)), { recursive: true });
      appendFileSync(join(cwd, path), `${name} was here.\n`);
    }
    sessions.push(id);
  }
  const [first, second] = sessions as [string, string];

  const notice = page.getByTestId("worktree-conflict-notice");
  const details = page.getByTestId("worktree-conflict-details");
  const openNotice = async (url: string, expanded: boolean) => {
    await page.goto(url);
    await expect(notice).toBeVisible();
    await expect(details).toHaveCount(0);
    if (expanded) {
      await notice.getByRole("button", { name: "펼치기" }).click();
      await expect(details).toContainText("overlapping-notes-file");
    }
    return notice;
  };
  for (const [suffix, expanded] of [
    ["collapsed", false],
    ["expanded", true],
  ] as const) {
    await measureMatrix(
      page,
      server,
      `conflict-new-session-${suffix}`,
      () => openNotice(`${server.url}/projects/${projectId}/new`, expanded),
      evidenceDir,
    );
    await measureMatrix(
      page,
      server,
      `conflict-session-${suffix}`,
      () => openNotice(`${server.url}/sessions/${first}`, expanded),
      evidenceDir,
      () => expectTranscriptUsable(page),
    );
  }
  await expect(details.locator(`a[href="/sessions/${second}"]`)).toBeVisible();
  await expect(details.locator(`a[href="/sessions/${first}"]`)).toHaveCount(0);

  writeFileSync(server.editFile, "");
  const risky = await createSession(page, server, projectId, "change the schema");
  await waitForReply(page, server, risky);
  rmSync(server.editFile);
  const briefing = page.getByTestId("diff-risk-briefing");
  await measureMatrix(
    page,
    server,
    "risk-briefing",
    async () => {
      await page.goto(`${server.url}/sessions/${risky}`);
      await expect(page.getByText("WORK_ASSIST_REPLY").first()).toBeVisible();
      await page.keyboard.press("Alt+1");
      await expect(briefing).toContainText("migrations/0001_init.sql");
      return briefing;
    },
    evidenceDir,
  );
  await expect(briefing).toHaveAttribute("data-risk-tier", "human_required");
  await expect(briefing).toContainText("DB 마이그레이션");
  await expect(briefing).toContainText(".github/workflows/ci.yml");
  const deleted = briefing.getByRole("listitem").filter({ hasText: "README.md" });
  await expect(deleted).toContainText("삭제된 파일");
  await api(page, server, "PATCH", "/settings", { appearance: { language: "en" } });
  await expect(deleted).toContainText("Deleted file");

  expect(pageErrors).toEqual([]);
});
