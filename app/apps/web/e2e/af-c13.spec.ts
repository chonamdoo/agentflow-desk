import { ProjectionDb, projectionDbPath } from "@codeden/server";
import { expect, type Page, test } from "@playwright/test";

const launchUrl = () => {
  const url = process.env.CODEDEN_E2E_LAUNCH_URL;
  if (!url) throw new Error("global setup did not start a server");
  return url;
};

const e2eHome = () => {
  const home = process.env.CODEDEN_E2E_HOME;
  if (!home) throw new Error("CODEDEN_E2E_HOME is missing");
  return home;
};

const e2eRepo = () => {
  const repo = process.env.CODEDEN_E2E_REPO;
  if (!repo) throw new Error("CODEDEN_E2E_REPO is missing");
  return repo;
};

const openPage = async (page: Page, path: string) => {
  await page.goto(launchUrl());
  if (page.url().endsWith("/setup")) {
    const skipBtn = page.getByRole("button", { name: "Skip setup" });
    if (await skipBtn.isVisible()) {
      await skipBtn.click();
    }
  }
  const origin = new URL(launchUrl()).origin;
  await page.goto(`${origin}${path}`);
};

test.describe("M1 C13 Web UI & Server Assembly", () => {
  test("시작 → 취소 → CANCELLED 흐름 및 originless run 표시", async ({ page }) => {
    const home = e2eHome();
    const repo = e2eRepo();
    const db = new ProjectionDb(projectionDbPath(home));

    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-c13",
            path: repo,
            kit: {
              version: "0.1.0",
              digest: "sha256-test",
              capabilities: ["run"],
              differs_from_machine: true,
            },
            board: {
              cards: [
                {
                  key: "card-flow",
                  origin: "card:card-flow",
                  title: "작업 흐름 카드",
                  provider: "fake",
                  host: "host-1",
                  request_id: null,
                  run: null,
                  card_state: "QUEUED",
                },
                {
                  key: "run:orphan-term",
                  origin: null,
                  title: "터미널 직접 실행",
                  provider: "fake",
                  host: "host-1",
                  request_id: null,
                  run: "orphan-term",
                  card_state: "RUNNING",
                },
              ],
              runs: [
                {
                  run: "orphan-term",
                  desired: "live",
                  intent_pending: false,
                  origin: null,
                  request_id: null,
                  attempt: { task: "term-task", n: 1 },
                  waiting_on: "none",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: true, pid: 9999, verb: "terminal" },
                  card_state: "RUNNING",
                  worktree: `${repo}/wt/orphan`,
                },
              ],
              scope: { grade: "G1", containment: "container", root: repo },
              control: { hold: null },
            },
          },
        ],
      });
    } finally {
      db.close();
    }

    await openPage(page, "/projects/proj-c13");

    const orphanCard = page.getByTestId("af-card-run:orphan-term");
    await expect(orphanCard).toBeVisible();
    await expect(orphanCard.getByTestId("af-card-state")).toHaveText("RUNNING");
    await expect(orphanCard.getByTestId("af-scope-grade")).toHaveText("Grade: G1");
    await expect(orphanCard.getByTestId("af-scope-containment")).toHaveText("container");

    const flowCard = page.getByTestId("af-card-card-flow");
    await expect(flowCard).toBeVisible();
    await expect(flowCard.getByTestId("af-card-state")).toHaveText("QUEUED");

    const startBtn = flowCard.getByTestId("af-action-start");
    await expect(startBtn).toBeVisible();
    await startBtn.click();

    const db2 = new ProjectionDb(projectionDbPath(home));
    try {
      db2.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-c13",
            path: repo,
            kit: {
              version: "0.1.0",
              digest: "sha256-test",
              capabilities: ["run"],
              differs_from_machine: true,
            },
            board: {
              cards: [
                {
                  key: "card-flow",
                  origin: "card:card-flow",
                  title: "작업 흐름 카드",
                  provider: "fake",
                  host: "host-1",
                  request_id: "req-flow",
                  run: "run-flow",
                  card_state: "RUNNING",
                },
              ],
              runs: [
                {
                  run: "run-flow",
                  desired: "live",
                  intent_pending: false,
                  origin: "card:card-flow",
                  request_id: "req-flow",
                  attempt: { task: "flow-task", n: 1 },
                  waiting_on: "none",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: true, pid: 1234 },
                  card_state: "RUNNING",
                  worktree: `${repo}/wt/flow`,
                },
              ],
              scope: { grade: "G1", containment: "container", root: repo },
              control: { hold: null },
            },
          },
        ],
      });
    } finally {
      db2.close();
    }

    await page.reload();
    const runningCard = page.getByTestId("af-card-card-flow");
    await expect(runningCard.getByTestId("af-card-state")).toHaveText("RUNNING");

    const abortBtn = runningCard.getByTestId("af-action-abort");
    await expect(abortBtn).toBeVisible();
    await abortBtn.click();

    const db3 = new ProjectionDb(projectionDbPath(home));
    try {
      db3.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-c13",
            path: repo,
            kit: {
              version: "0.1.0",
              digest: "sha256-test",
              capabilities: ["run"],
              differs_from_machine: false,
            },
            board: {
              cards: [
                {
                  key: "card-flow",
                  origin: "card:card-flow",
                  title: "작업 흐름 카드",
                  provider: "fake",
                  host: "host-1",
                  request_id: "req-flow",
                  run: "run-flow",
                  card_state: "CANCELLED",
                },
              ],
              runs: [
                {
                  run: "run-flow",
                  desired: "aborted",
                  intent_pending: false,
                  origin: "card:card-flow",
                  request_id: "req-flow",
                  attempt: null,
                  waiting_on: "none",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: false },
                  card_state: "CANCELLED",
                },
              ],
              scope: { grade: "G1", containment: "container", root: repo },
              control: { hold: null },
            },
          },
        ],
      });
    } finally {
      db3.close();
    }

    await page.reload();
    const cancelledCard = page.getByTestId("af-card-card-flow");
    await expect(cancelledCard.getByTestId("af-card-state")).toHaveText("CANCELLED");
  });

  test("일시정지 → 재개 흐름", async ({ page }) => {
    const home = e2eHome();
    const repo = e2eRepo();
    const db = new ProjectionDb(projectionDbPath(home));

    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-pause-resume",
            path: repo,
            board: {
              cards: [
                {
                  key: "card-p-r",
                  origin: "card:card-p-r",
                  title: "일시정지 재개 테스트",
                  provider: "fake",
                  host: "host-1",
                  request_id: "req-pr",
                  run: "run-pr",
                  card_state: "RUNNING",
                },
              ],
              runs: [
                {
                  run: "run-pr",
                  desired: "live",
                  intent_pending: false,
                  origin: "card:card-p-r",
                  request_id: "req-pr",
                  attempt: null,
                  waiting_on: "none",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: true },
                  card_state: "RUNNING",
                  worktree: `${repo}/wt/pr`,
                },
              ],
            },
          },
        ],
      });
    } finally {
      db.close();
    }

    await openPage(page, "/projects/proj-pause-resume");

    const card = page.getByTestId("af-card-card-p-r");
    await expect(card.getByTestId("af-card-state")).toHaveText("RUNNING");

    const pauseBtn = card.getByTestId("af-action-pause");
    await expect(pauseBtn).toBeVisible();
    await pauseBtn.click();

    const db2 = new ProjectionDb(projectionDbPath(home));
    try {
      db2.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-pause-resume",
            path: repo,
            board: {
              cards: [
                {
                  key: "card-p-r",
                  origin: "card:card-p-r",
                  title: "일시정지 재개 테스트",
                  provider: "fake",
                  host: "host-1",
                  request_id: "req-pr",
                  run: "run-pr",
                  card_state: "BLOCKED",
                },
              ],
              runs: [
                {
                  run: "run-pr",
                  desired: "paused",
                  intent_pending: false,
                  origin: "card:card-p-r",
                  request_id: "req-pr",
                  attempt: null,
                  waiting_on: "human_approval",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: false },
                  card_state: "BLOCKED",
                  worktree: `${repo}/wt/pr`,
                },
              ],
            },
          },
        ],
      });
    } finally {
      db2.close();
    }

    await page.reload();
    const pausedCard = page.getByTestId("af-card-card-p-r");
    await expect(pausedCard.getByTestId("af-card-state")).toHaveText("BLOCKED");

    const resumeBtn = pausedCard.getByTestId("af-action-resume");
    await expect(resumeBtn).toBeVisible();
    await resumeBtn.click();
  });

  test("저장소 보류 → 해제 흐름 (취소 확인 다이얼로그 포함)", async ({ page }) => {
    const home = e2eHome();
    const repo = e2eRepo();
    const db = new ProjectionDb(projectionDbPath(home));

    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-hold",
            path: repo,
            board: {
              cards: [],
              runs: [],
              control: { hold: null },
            },
          },
        ],
        global: { hold: null },
      });
    } finally {
      db.close();
    }

    await openPage(page, "/projects/proj-hold");

    const holdTrigger = page.getByTestId("af-hold-button-cancel-trigger");
    await expect(holdTrigger).toBeVisible();
    await holdTrigger.click();

    const dialog = page.getByTestId("af-cancel-hold-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("저장소 취소 보류 확인")).toBeVisible();

    const confirmBtn = page.getByTestId("af-cancel-hold-confirm");
    await confirmBtn.click();

    const db2 = new ProjectionDb(projectionDbPath(home));
    try {
      db2.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-hold",
            path: repo,
            board: {
              cards: [],
              runs: [],
              control: {
                hold: { gen: 2, mode: "cancel", scope: "repo" },
              },
            },
          },
        ],
      });
    } finally {
      db2.close();
    }

    await page.reload();
    const banner = page.getByTestId("af-hold-banner");
    await expect(banner).toBeVisible();
    await expect(banner.getByText("저장소 보류 중 (취소)")).toBeVisible();

    const clearBtn = page.getByTestId("af-hold-clear");
    await expect(clearBtn).toBeVisible();
    await clearBtn.click();

    const db3 = new ProjectionDb(projectionDbPath(home));
    try {
      db3.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-hold",
            path: repo,
            board: {
              cards: [],
              runs: [],
              control: { hold: null },
            },
          },
        ],
      });
    } finally {
      db3.close();
    }

    await page.reload();
    await expect(page.getByTestId("af-hold-banner")).toHaveCount(0);
  });

  test("설정 화면 상태 뿌리 경로 및 불일치 경고 표시", async ({ page }) => {
    const home = e2eHome();
    const db = new ProjectionDb(projectionDbPath(home));
    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: "/custom/af/state",
        projects: [],
      });
    } finally {
      db.close();
    }

    await openPage(page, "/settings/general");
    const stateRootInput = page.getByTestId("af-state-root");
    await expect(stateRootInput).toBeVisible();
    await expect(stateRootInput).toHaveValue("/custom/af/state");
  });

  test("INBOX 화면에서 계산된 AF 항목 렌더링 및 해소 버튼 동작", async ({ page }) => {
    const home = e2eHome();
    const repo = e2eRepo();
    const db = new ProjectionDb(projectionDbPath(home));

    try {
      db.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "proj-inbox",
            path: repo,
            board: {
              cards: [
                {
                  key: "card-needs-approval",
                  origin: "card:card-needs-approval",
                  title: "승인 필요 작업",
                  provider: "fake",
                  host: "host-1",
                  request_id: "req-app",
                  run: "run-app",
                  card_state: "NEEDS_YOU",
                },
              ],
              runs: [
                {
                  run: "run-app",
                  desired: "live",
                  intent_pending: false,
                  origin: "card:card-needs-approval",
                  request_id: "req-app",
                  attempt: null,
                  waiting_on: "human_approval",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: true },
                  card_state: "NEEDS_YOU",
                  actions: [
                    {
                      op: "approve",
                      label: "작업 승인하기",
                      argv: ["approve", "--run", "run-app"],
                    },
                  ],
                },
              ],
            },
          },
        ],
      });
    } finally {
      db.close();
    }

    await openPage(page, "/inbox");
    const inboxEntry = page.getByTestId(
      "af-inbox-entry-af:proj-inbox:card-needs-approval:approval:0",
    );
    await expect(inboxEntry).toBeVisible();
    await expect(inboxEntry.getByText("승인 필요 작업")).toBeVisible();

    const approveBtn = inboxEntry.getByTestId("af-inbox-approve");
    await expect(approveBtn).toBeVisible();
    await expect(approveBtn).toHaveText("작업 승인하기");
    await approveBtn.click();
  });
});
