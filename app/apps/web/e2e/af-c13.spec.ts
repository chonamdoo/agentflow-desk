import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

interface AfInvokerCallRecord {
  seq: number;
  kind: "read" | "write";
  argv: string[];
  exe: string;
  code: number;
  human: boolean;
}

const readAfCalls = (): AfInvokerCallRecord[] => {
  const callsFile = join(server.home, "af-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf-8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
};

const applyE2eSnapshot = (snapshot: Record<string, unknown>) => {
  writeFileSync(join(server.afStateDir, "board.json"), JSON.stringify(snapshot));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "snapshot", at: Date.now() })}\n`,
  );
};

const openPage = async (page: Page, path: string) => {
  await page.goto(server.launchUrl);
  if (page.url().endsWith("/setup")) {
    const skipBtn = page.getByRole("button", { name: "Skip setup" });
    if (await skipBtn.isVisible()) {
      await skipBtn.click();
    }
  }
  const origin = new URL(server.launchUrl).origin;
  await page.goto(`${origin}${path}`);
};

test.describe("M1 C13 Web UI & Server Assembly", () => {
  test.beforeAll(async () => {
    server = await startE2eServer();
  });
  test.afterAll(async () => {
    await server?.stop();
  });

  test("시작 → 취소 → CANCELLED 흐름 및 originless run 표시", async ({ page }) => {
    const repo = server.repo;
    const queuedRequestId = "8f62d477-88f1-4c9b-9792-183fec6dd677";

    applyE2eSnapshot({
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
                key: "card:queued",
                origin: "card:queued",
                title: "대기 중인 작업",
                provider: "claude",
                host: "host-1",
                request_id: queuedRequestId,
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
                scope: {
                  frozen: false,
                  leaves: [{ leaf: "leaf-term", members: 1, supervisor_alive: true }],
                },
                cleanup: { pending: ["stale-dir"], recovery: [] },
                lock: { held: true, pid: 9999, verb: "terminal" },
                card_state: "WORKING",
                worktree: `${repo}/wt/orphan`,
              },
            ],
            requests: [
              {
                request_id: queuedRequestId,
                origin: "card:queued",
                run: "run-queued",
                title: "대기 중인 작업",
                provider: "claude",
                state: "queued",
                cleanup: { pending: [], recovery: [] },
              },
            ],
            scope: { grade: "A", containment: "landlock", root: repo },
            control: { hold: null },
          },
        },
      ],
    });

    await openPage(page, "/projects/proj-c13");

    const sidebarKit = page.getByTestId("sidebar-af-kit-version");
    await expect(sidebarKit).toBeVisible();
    await expect(sidebarKit).toHaveText("v0.1.0");

    const sidebarDiffers = page.getByTestId("sidebar-af-kit-differs");
    await expect(sidebarDiffers).toBeVisible();
    await expect(sidebarDiffers).toHaveText("기계와 다름");

    const kitVersion = page.getByTestId("af-kit-version");
    await expect(kitVersion).toBeVisible();
    await expect(kitVersion).toHaveText("kit v0.1.0");

    const kitDiffers = page.getByTestId("af-kit-differs");
    await expect(kitDiffers).toBeVisible();
    await expect(kitDiffers).toHaveText("기계와 다름");

    await expect(page.getByTestId("af-kit-install")).toBeVisible();
    const kitInstallBtn = page.getByTestId("sidebar-af-kit-install");
    await expect(kitInstallBtn).toBeVisible();
    const [installRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/install") && res.status() === 200),
      kitInstallBtn.click(),
    ]);
    expect(installRes.status()).toBe(200);

    await expect
      .poll(() => {
        const installCall = readAfCalls().find((c) => c.argv[0] === "install");
        return Boolean(
          installCall?.argv.includes("--project") &&
            installCall.argv.includes("proj-c13") &&
            installCall.code === 0 &&
            installCall.human,
        );
      })
      .toBe(true);

    const orphanCard = page.getByTestId("af-card-run:orphan-term");
    await expect(orphanCard).toBeVisible();
    await expect(orphanCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(orphanCard.getByTestId("af-scope-grade")).toHaveText("Grade: A");
    await expect(orphanCard.getByTestId("af-scope-containment")).toHaveText("landlock");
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

    const queuedCard = page.getByTestId("af-card-card:queued");
    await expect(queuedCard.getByTestId("af-card-state")).toHaveText("QUEUED");
    await expect(queuedCard.getByRole("button", { name: "시작", exact: true })).toHaveCount(0);
    await expect(queuedCard.getByTestId("af-action-restart")).toHaveCount(0);
    await queuedCard.getByTestId("af-action-abort").click();
    await expect
      .poll(() =>
        readAfCalls().some(
          (call) =>
            call.argv[0] === "abort" &&
            call.argv[1] === "--request" &&
            call.argv[2] === queuedRequestId &&
            call.human,
        ),
      )
      .toBe(true);

    await page.getByTestId("af-action-new-task").click();

    const startDialog = page.getByTestId("af-start-dialog");
    await expect(startDialog).toBeVisible();
    await page.getByTestId("af-task-title-input").fill("작업 흐름 카드");
    await page.getByTestId("af-task-desc-input").fill("flow execution description");

    const [startRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/start") && res.status() === 200),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(startRes.status()).toBe(200);
    await expect(startDialog).toBeHidden();
    const { requested, origin, run } = (await startRes.json()) as {
      requested: string;
      origin: string;
      run: string;
    };
    expect(origin).toMatch(/^card:/);
    expect(requested).toMatch(/^[0-9a-f-]{36}$/);
    expect(run).toBe("run-e2e");

    await expect
      .poll(() => {
        const startCall = readAfCalls().find((c) => c.argv[0] === "start");
        if (!startCall) return false;
        return (
          startCall.argv.includes("--title") &&
          startCall.argv.includes("--provider") &&
          startCall.argv.includes("claude") &&
          startCall.argv.includes("--composition") &&
          startCall.argv.includes("single") &&
          startCall.argv.includes("flow execution description") &&
          startCall.code === 0 &&
          startCall.human
        );
      })
      .toBe(true);

    applyE2eSnapshot({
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
                key: origin,
                origin,
                title: "작업 흐름 카드",
                provider: "claude",
                host: "host-1",
                request_id: requested,
                run,
                card_state: "WORKING",
              },
            ],
            runs: [
              {
                run,
                desired: "live",
                intent_pending: false,
                origin,
                request_id: requested,
                attempt: { task: "flow-task", n: 1 },
                waiting_on: "none",
                scope: {
                  frozen: false,
                  leaves: [{ leaf: "leaf-flow", members: 1, supervisor_alive: true }],
                },
                cleanup: { pending: [], recovery: [] },
                lock: { held: true, pid: 1234 },
                card_state: "WORKING",
                worktree: `${repo}/wt/flow`,
              },
            ],
            scope: { grade: "A", containment: "landlock", root: repo },
            control: { hold: null },
          },
        },
      ],
    });

    const workingCard = page.getByTestId(`af-card-${origin}`);
    await expect(workingCard.getByTestId("af-card-state")).toHaveText("WORKING");

    const abortBtn = workingCard.getByTestId("af-action-abort");
    await expect(abortBtn).toBeVisible();

    const [abortRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/abort") && res.status() === 200),
      abortBtn.click(),
    ]);
    expect(abortRes.status()).toBe(200);

    await expect
      .poll(() => {
        const abortCall = readAfCalls().find(
          (c) => c.argv[0] === "abort" && c.argv[1] === "--origin",
        );
        return Boolean(
          abortCall?.argv.includes("--origin") &&
            abortCall.argv.includes(origin) &&
            abortCall.code === 0 &&
            abortCall.human,
        );
      })
      .toBe(true);

    applyE2eSnapshot({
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
                key: origin,
                origin,
                title: "작업 흐름 카드",
                provider: "claude",
                host: "host-1",
                request_id: requested,
                run,
                card_state: "CANCELLED",
              },
            ],
            runs: [
              {
                run,
                desired: "aborted",
                intent_pending: false,
                origin,
                request_id: requested,
                attempt: null,
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "CANCELLED",
              },
            ],
            scope: { grade: "A", containment: "landlock", root: repo },
            control: { hold: null },
          },
        },
      ],
    });

    const cancelledCard = page.getByTestId(`af-card-${origin}`);
    await expect(cancelledCard.getByTestId("af-card-state")).toHaveText("CANCELLED");
    await expect(cancelledCard.getByTestId("af-action-restart")).toBeVisible();
  });

  test("일시정지 → 재개 흐름", async ({ page }) => {
    const repo = server.repo;

    applyE2eSnapshot({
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
                scope: {
                  frozen: false,
                  leaves: [{ leaf: "leaf-pr", members: 1, supervisor_alive: true }],
                },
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

    const [pauseRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/pause") && res.status() === 200),
      pauseBtn.click(),
    ]);
    expect(pauseRes.status()).toBe(200);

    await expect
      .poll(() => {
        const pauseCall = readAfCalls().find((c) => c.argv[0] === "pause");
        return Boolean(
          pauseCall?.argv.includes("--run") &&
            pauseCall.argv.includes("run-pr") &&
            pauseCall.code === 0 &&
            pauseCall.human,
        );
      })
      .toBe(true);

    applyE2eSnapshot({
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

    const pausedCard = page.getByTestId("af-card-card-p-r");
    await expect(pausedCard.getByTestId("af-card-state")).toHaveText("PAUSED");

    const resumeBtn = pausedCard.getByTestId("af-action-resume");
    await expect(resumeBtn).toBeVisible();

    const [resumeRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/resume") && res.status() === 200),
      resumeBtn.click(),
    ]);
    expect(resumeRes.status()).toBe(200);

    await expect
      .poll(() => {
        const resumeCall = readAfCalls().find((c) => c.argv[0] === "resume");
        return Boolean(
          resumeCall?.argv.includes("--run") &&
            resumeCall.argv.includes("run-pr") &&
            resumeCall.code === 0 &&
            resumeCall.human,
        );
      })
      .toBe(true);
  });

  test("저장소 보류 → 해제 흐름 (취소 확인 다이얼로그 포함)", async ({ page }) => {
    const repo = server.repo;

    applyE2eSnapshot({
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
    const [holdRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/hold") && res.status() === 200),
      confirmBtn.click(),
    ]);
    expect(holdRes.status()).toBe(200);

    await expect
      .poll(() => {
        const holdCall = readAfCalls().find(
          (c) => c.argv[0] === "hold" && c.argv.includes("--cancel"),
        );
        return Boolean(holdCall && holdCall.code === 0 && holdCall.human);
      })
      .toBe(true);

    applyE2eSnapshot({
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

    const banner = page.getByTestId("af-hold-banner");
    await expect(banner).toBeVisible();
    await expect(banner.getByText("저장소 보류 중 (취소)")).toBeVisible();

    const clearBtn = page.getByTestId("af-hold-clear");
    await expect(clearBtn).toBeVisible();

    const [clearRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/hold") && res.status() === 200),
      clearBtn.click(),
    ]);
    expect(clearRes.status()).toBe(200);

    await expect
      .poll(() => {
        const clearCall = readAfCalls().find(
          (c) => c.argv[0] === "hold" && c.argv.includes("--clear"),
        );
        return Boolean(clearCall && clearCall.code === 0 && clearCall.human);
      })
      .toBe(true);

    applyE2eSnapshot({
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

    await expect(page.getByTestId("af-hold-banner")).toHaveCount(0);
  });

  test("설정 화면 상태 뿌리 경로 및 불일치 경고 표시", async ({ page }) => {
    applyE2eSnapshot({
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
    const repo = server.repo;

    applyE2eSnapshot({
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

    const [actRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/act") && res.status() === 200),
      approveBtn.click(),
    ]);
    expect(actRes.status()).toBe(200);

    await expect
      .poll(() => {
        const approveCall = readAfCalls().find((c) => c.argv[0] === "approve");
        return Boolean(
          approveCall?.argv.includes("--run") &&
            approveCall.argv.includes("run-app") &&
            approveCall.code === 0 &&
            approveCall.human,
        );
      })
      .toBe(true);
  });
});
