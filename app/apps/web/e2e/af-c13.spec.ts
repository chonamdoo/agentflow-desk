import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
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

const e2eAfState = () => {
  const dir = process.env.CODEDEN_E2E_AF_STATE;
  if (!dir) throw new Error("CODEDEN_E2E_AF_STATE is missing");
  return dir;
};

const readAfCalls = (): Array<{ cmd: string; args: string[] }> => {
  const callsFile = join(e2eAfState(), "af-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf-8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
};

const applyE2eSnapshot = (home: string, snapshot: Parameters<ProjectionDb["applySnapshot"]>[0]) => {
  const db = new ProjectionDb(projectionDbPath(home));
  try {
    db.applySnapshot(snapshot);
  } finally {
    db.close();
  }
  writeFileSync(join(e2eAfState(), "board.json"), JSON.stringify(snapshot));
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

    applyE2eSnapshot(home, {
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
                provider: "claude",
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
                card_state: "WORKING",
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
                cleanup: { pending: ["stale-dir"], recovery: [] },
                lock: { held: true, pid: 9999, verb: "terminal" },
                card_state: "WORKING",
                worktree: `${repo}/wt/orphan`,
              },
            ],
            scope: { grade: "G1", containment: "container", root: repo },
            control: { hold: null },
          },
        },
      ],
    });

    await openPage(page, "/projects/proj-c13");

    const kitVersion = page.getByTestId("af-kit-version");
    await expect(kitVersion).toBeVisible();
    await expect(kitVersion).toHaveText("kit v0.1.0");

    const kitDiffers = page.getByTestId("af-kit-differs");
    await expect(kitDiffers).toBeVisible();
    await expect(kitDiffers).toHaveText("기계와 다름");

    const kitInstallBtn = page.getByTestId("af-kit-install");
    await expect(kitInstallBtn).toBeVisible();
    await kitInstallBtn.click();
    await expect.poll(() => readAfCalls().some((c) => c.cmd === "install")).toBe(true);

    const orphanCard = page.getByTestId("af-card-run:orphan-term");
    await expect(orphanCard).toBeVisible();
    await expect(orphanCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(orphanCard.getByTestId("af-scope-grade")).toHaveText("Grade: G1");
    await expect(orphanCard.getByTestId("af-scope-containment")).toHaveText("container");
    await expect(orphanCard.getByTestId("af-action-claim")).toHaveCount(0);

    const selectOrphanRunBtn = orphanCard.getByTestId("af-card-select-run-orphan-term");
    await expect(selectOrphanRunBtn).toBeVisible();
    await selectOrphanRunBtn.click();

    const runPanel = page.getByTestId("af-run-panel");
    await expect(runPanel).toBeVisible();
    await expect(runPanel).toContainText("Run orphan-term");
    await expect(runPanel).toContainText("term-task (#1)");
    await expect(runPanel).toContainText("점유 중 (PID: 9999) [terminal]");
    await expect(runPanel).toContainText("stale-dir");

    const flowCard = page.getByTestId("af-card-card-flow");
    await expect(flowCard).toBeVisible();
    await expect(flowCard.getByTestId("af-card-state")).toHaveText("QUEUED");

    const startBtn = flowCard.getByTestId("af-action-start");
    await expect(startBtn).toBeVisible();
    await startBtn.click();

    const startDialog = page.getByTestId("af-start-dialog");
    await expect(startDialog).toBeVisible();
    await page.getByTestId("af-task-desc-input").fill("flow execution description");
    await page.getByTestId("af-start-dialog-submit").click();
    await expect(startDialog).toBeHidden();

    await expect
      .poll(() => {
        const startCall = readAfCalls().find((c) => c.cmd === "start");
        if (!startCall) return false;
        return (
          startCall.args.includes("--title") &&
          startCall.args.includes("--provider") &&
          startCall.args.includes("claude") &&
          startCall.args.includes("--composition") &&
          startCall.args.includes("single") &&
          startCall.args.includes("flow execution description")
        );
      })
      .toBe(true);

    applyE2eSnapshot(home, {
      schema: "af-board/1",
      state_root: "/var/af/state",
      projects: [
        {
          id: "proj-c13",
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
                key: "card-flow",
                origin: "card:card-flow",
                title: "작업 흐름 카드",
                provider: "claude",
                host: "host-1",
                request_id: "req-flow",
                run: "run-flow",
                card_state: "WORKING",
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
                card_state: "WORKING",
                worktree: `${repo}/wt/flow`,
              },
            ],
            scope: { grade: "G1", containment: "container", root: repo },
            control: { hold: null },
          },
        },
      ],
    });

    await page.reload();
    const workingCard = page.getByTestId("af-card-card-flow");
    await expect(workingCard.getByTestId("af-card-state")).toHaveText("WORKING");

    const abortBtn = workingCard.getByTestId("af-action-abort");
    await expect(abortBtn).toBeVisible();
    await abortBtn.click();

    await expect
      .poll(() => {
        const abortCall = readAfCalls().find((c) => c.cmd === "abort");
        return Boolean(
          abortCall?.args.includes("--origin") && abortCall.args.includes("card:card-flow"),
        );
      })
      .toBe(true);

    applyE2eSnapshot(home, {
      schema: "af-board/1",
      state_root: "/var/af/state",
      projects: [
        {
          id: "proj-c13",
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
                key: "card-flow",
                origin: "card:card-flow",
                title: "작업 흐름 카드",
                provider: "claude",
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

    await page.reload();
    const cancelledCard = page.getByTestId("af-card-card-flow");
    await expect(cancelledCard.getByTestId("af-card-state")).toHaveText("CANCELLED");
    await expect(cancelledCard.getByTestId("af-action-restart")).toBeVisible();
  });

  test("일시정지 → 재개 흐름", async ({ page }) => {
    const home = e2eHome();
    const repo = e2eRepo();

    applyE2eSnapshot(home, {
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
                provider: "claude",
                host: "host-1",
                request_id: "req-pr",
                run: "run-pr",
                card_state: "WORKING",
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
                card_state: "WORKING",
                worktree: `${repo}/wt/pr`,
              },
            ],
          },
        },
      ],
    });

    await openPage(page, "/projects/proj-pause-resume");

    const card = page.getByTestId("af-card-card-p-r");
    await expect(card.getByTestId("af-card-state")).toHaveText("WORKING");

    const pauseBtn = card.getByTestId("af-action-pause");
    await expect(pauseBtn).toBeVisible();
    await pauseBtn.click();

    await expect
      .poll(() => {
        const pauseCall = readAfCalls().find((c) => c.cmd === "pause");
        return Boolean(pauseCall?.args.includes("--run") && pauseCall.args.includes("run-pr"));
      })
      .toBe(true);

    applyE2eSnapshot(home, {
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
                provider: "claude",
                host: "host-1",
                request_id: "req-pr",
                run: "run-pr",
                card_state: "PAUSED",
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
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "PAUSED",
                worktree: `${repo}/wt/pr`,
              },
            ],
          },
        },
      ],
    });

    await page.reload();
    const pausedCard = page.getByTestId("af-card-card-p-r");
    await expect(pausedCard.getByTestId("af-card-state")).toHaveText("PAUSED");

    const resumeBtn = pausedCard.getByTestId("af-action-resume");
    await expect(resumeBtn).toBeVisible();
    await resumeBtn.click();

    await expect
      .poll(() => {
        const resumeCall = readAfCalls().find((c) => c.cmd === "resume");
        return Boolean(resumeCall?.args.includes("--run") && resumeCall.args.includes("run-pr"));
      })
      .toBe(true);
  });

  test("저장소 보류 → 해제 흐름 (취소 확인 다이얼로그 포함)", async ({ page }) => {
    const home = e2eHome();
    const repo = e2eRepo();

    applyE2eSnapshot(home, {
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

    await openPage(page, "/projects/proj-hold");

    const holdTrigger = page.getByTestId("af-hold-button-cancel-trigger");
    await expect(holdTrigger).toBeVisible();
    await holdTrigger.click();

    const dialog = page.getByTestId("af-cancel-hold-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("저장소 취소 보류 확인")).toBeVisible();

    const confirmBtn = page.getByTestId("af-cancel-hold-confirm");
    await confirmBtn.click();

    await expect
      .poll(() => {
        const holdCall = readAfCalls().find((c) => c.cmd === "hold" && c.args.includes("--cancel"));
        return Boolean(holdCall);
      })
      .toBe(true);

    applyE2eSnapshot(home, {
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

    await page.reload();
    const banner = page.getByTestId("af-hold-banner");
    await expect(banner).toBeVisible();
    await expect(banner.getByText("저장소 보류 중 (취소)")).toBeVisible();

    const clearBtn = page.getByTestId("af-hold-clear");
    await expect(clearBtn).toBeVisible();
    await clearBtn.click();

    await expect
      .poll(() => {
        const clearCall = readAfCalls().find((c) => c.cmd === "hold" && c.args.includes("--clear"));
        return Boolean(clearCall);
      })
      .toBe(true);

    applyE2eSnapshot(home, {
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

    await page.reload();
    await expect(page.getByTestId("af-hold-banner")).toHaveCount(0);
  });

  test("설정 화면 상태 뿌리 경로 및 불일치 경고 표시", async ({ page }) => {
    const home = e2eHome();
    applyE2eSnapshot(home, {
      schema: "af-board/1",
      state_root: "/custom/af/state",
      projects: [],
    });

    await openPage(page, "/settings/general");
    const stateRootInput = page.getByTestId("af-state-root");
    await expect(stateRootInput).toBeVisible();
    await expect(stateRootInput).toHaveValue("/custom/af/state");

    const mismatchAlert = page.getByTestId("af-state-root-mismatch");
    await expect(mismatchAlert).toBeVisible();
    await expect(mismatchAlert).toContainText("differs from af state root");
  });

  test("INBOX 화면에서 계산된 AF 항목 렌더링 및 해소 버튼 동작", async ({ page }) => {
    const home = e2eHome();
    const repo = e2eRepo();

    applyE2eSnapshot(home, {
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
                provider: "claude",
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

    await expect
      .poll(() => {
        const approveCall = readAfCalls().find((c) => c.cmd === "approve");
        return Boolean(approveCall?.args.includes("--run") && approveCall.args.includes("run-app"));
      })
      .toBe(true);
  });
});
