import { execFileSync } from "node:child_process";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

import { requestedAfWrites } from "./support/af-calls";
import { proxyPageTraffic } from "./support/proxied-server";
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

const seedE2eSnapshot = (snapshot: Record<string, unknown>) => {
  const seededBoard = join(server.afStateDir, "board.seed.json");
  writeFileSync(seededBoard, JSON.stringify(snapshot));
  renameSync(seededBoard, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
};

const expectHumanCall = async (argv: string[]) => {
  await expect
    .poll(readAfCalls)
    .toContainEqual(expect.objectContaining({ argv, code: 0, human: true, exe: server.afBin }));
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

const C13_HOST_ID = "0190a1b2-c3d4-7e5f-8a9b-0000000000c1";

test.describe("M1 C13 Web UI & Server Assembly", () => {
  test.beforeAll(async () => {
    server = await startE2eServer({
      useAfStub: true,
      env: (_, env) => ({ ...env, AF_STUB_HOST_ID: C13_HOST_ID }),
    });
  });
  test.afterAll(async () => {
    await server?.stop();
  });

  test("시작 → 취소 → CANCELLED 흐름 및 originless run 표시", async ({ page }) => {
    const repo = server.repo;
    const otherRepo = join(server.userHome, "other-c13-repo");
    mkdirSync(otherRepo, { recursive: true });
    const queuedRequestId = "8f62d477-88f1-4c9b-9792-183fec6dd677";

    seedE2eSnapshot({
      schema: "af-board/1",
      state_root: server.afStateDir,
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
            ],
            runs: [],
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
            scope: { grade: "A", root: repo },
            control: { hold: null },
          },
        },
        {
          id: "proj-c13-other",
          path: otherRepo,
          kit: {
            version: "0.2.0",
            digest: "sha256-other",
            capabilities: ["run"],
            differs_from_machine: false,
          },
          board: {
            cards: [
              {
                key: "run:orphan-term",
                origin: null,
                title: "다른 프로젝트 동일 run",
                provider: "claude",
                host: "host-1",
                request_id: null,
                run: "orphan-term",
                card_state: "ABORTING",
              },
            ],
            runs: [
              {
                run: "orphan-term",
                desired: "aborted",
                intent_pending: false,
                origin: null,
                request_id: null,
                attempt: { task: "other-task", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: ["other-stale-dir"], recovery: [] },
                lock: { held: false },
                card_state: "ABORTING",
                worktree: join(otherRepo, "wt", "orphan-term"),
              },
            ],
            requests: [],
            scope: { grade: "A", root: otherRepo },
            control: { hold: null },
          },
        },
      ],
    });

    await openPage(page, "/projects/proj-c13?tab=settings");

    const kitVersion = page.getByTestId("af-kit-version");
    await expect(kitVersion).toBeVisible();
    await expect(kitVersion).toHaveText("v0.1.0");

    const kitDiffers = page.getByTestId("af-kit-differs");
    await expect(kitDiffers).toBeVisible();
    await expect(kitDiffers).toHaveText("업데이트 필요");

    const kitInstallBtn = page.getByTestId("af-kit-install");
    await expect(kitInstallBtn).toBeVisible();
    const [installRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/install") && res.status() === 200),
      kitInstallBtn.click(),
    ]);
    expect(installRes.status()).toBe(200);

    await expectHumanCall(["install", "--project", "proj-c13"]);
    await expect(kitVersion).toHaveText("v0.2.0");
    await expect(kitDiffers).toHaveCount(0);

    await page.getByTestId("project-tab-work").click();

    const orphanCard = page.getByTestId("af-card-run:orphan-term");
    await expect(orphanCard).toHaveCount(0);
    const terminalStart = [
      "start",
      "--title",
      "터미널 직접 실행",
      "--provider",
      "claude",
      "terminal work",
    ];
    const terminalOutput = execFileSync(server.afBin, terminalStart, {
      cwd: repo,
      env: { ...process.env, AGENT_FLOW_STATE_ROOT: server.afStateDir },
      encoding: "utf8",
    });
    expect(JSON.parse(terminalOutput)).toEqual({ run: "orphan-term" });
    const terminalCalls = readFileSync(join(server.afStateDir, "af-calls.jsonl"), "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line));
    expect(terminalCalls).toContainEqual({ cmd: "start", args: terminalStart.slice(1) });
    await expect(orphanCard).toBeVisible();
    await expect(orphanCard).toContainText("터미널 직접 실행");
    await expect(orphanCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(orphanCard.getByTestId("af-scope-grade")).toHaveText("Grade: A");
    await expect(orphanCard.getByTestId("af-scope-containment")).toHaveCount(0);
    const checkScopeBtn = page.getByRole("button", { name: /^(격리 상태 확인|Check isolation)$/ });
    await expect(checkScopeBtn).toBeVisible();
    const [doctorRes] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname === "/api/af/doctor"),
      checkScopeBtn.click(),
    ]);
    expect(doctorRes.status()).toBe(200);
    await expect(orphanCard.getByTestId("af-scope-containment")).toHaveText("landlock");
    await expect.poll(readAfCalls).toContainEqual(
      expect.objectContaining({
        argv: ["doctor", "--project", "proj-c13"],
        code: 0,
        human: false,
        exe: server.afBin,
      }),
    );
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

    const authHeaders = { authorization: `Bearer ${server.token}` };
    const writesBeforeMissingReconcile = requestedAfWrites(readAfCalls()).length;
    for (const invalidBody of [
      { project: "proj-c13", argv: ["--project", "proj-c13-other", "--all"] },
      { project: "proj-c13", argv: ["--project=proj-c13-other", "--all"] },
      { project: "proj-c13", run: "orphan-term", all: true },
      { project: "proj-c13", run: "orphan-term", argv: ["--all"] },
      { project: "proj-c13", run: "orphan-term", argv: ["--run", "other"] },
      { argv: ["--project", "proj-c13", "--project", "proj-c13-other", "--all"] },
      { project: "   ", all: true },
    ]) {
      const badReconcile = await page.request.post(`${server.url}/api/af/reconcile`, {
        headers: authHeaders,
        data: invalidBody,
      });
      expect(badReconcile.status()).toBe(400);
      expect(await badReconcile.json()).toMatchObject({ error: { code: "invalid_request" } });
    }
    for (const missingBody of [
      { project: "proj-does-not-exist", run: "orphan-term" },
      { project: "proj-does-not-exist", all: true },
      { project: server.home, run: "orphan-term" },
    ]) {
      const missingProjReconcile = await page.request.post(`${server.url}/api/af/reconcile`, {
        headers: authHeaders,
        data: missingBody,
      });
      expect(missingProjReconcile.status()).toBe(404);
      expect(await missingProjReconcile.json()).toMatchObject({
        error: { code: "project_not_found" },
      });
    }
    expect(requestedAfWrites(readAfCalls())).toHaveLength(writesBeforeMissingReconcile);

    const scopedAllReconcile = await page.request.post(`${server.url}/api/af/reconcile`, {
      headers: authHeaders,
      data: { project: "proj-c13", all: true },
    });
    expect(scopedAllReconcile.status()).toBe(200);
    expect(await scopedAllReconcile.json()).toMatchObject({ code: 0 });
    await expectHumanCall(["reconcile", "--project", "proj-c13", "--all"]);

    const boardAfterScopedAll = JSON.parse(
      readFileSync(join(server.afStateDir, "board.json"), "utf8"),
    ) as {
      projects: Array<{
        id: string;
        board: { runs: Array<{ run: string; card_state: string; cleanup: { pending: string[] } }> };
      }>;
    };
    const otherAfterScopedAll = boardAfterScopedAll.projects
      .find((p) => p.id === "proj-c13-other")
      ?.board.runs.find((r) => r.run === "orphan-term");
    expect(otherAfterScopedAll?.card_state).toBe("ABORTING");
    expect(otherAfterScopedAll?.cleanup.pending).toEqual(["other-stale-dir"]);

    await orphanCard.getByTestId("af-action-reconcile").click();
    await expectHumanCall(["reconcile", "--project", "proj-c13", "--run", "orphan-term"]);
    await expect(orphanCard.getByTestId("af-cleanup-pending")).toHaveCount(0);
    await expect(runPanel).not.toContainText("stale-dir");

    const boardAfterScopedReconcile = JSON.parse(
      readFileSync(join(server.afStateDir, "board.json"), "utf8"),
    ) as {
      projects: Array<{
        id: string;
        board: { runs: Array<{ run: string; card_state: string; cleanup: { pending: string[] } }> };
      }>;
    };
    const otherAfterScoped = boardAfterScopedReconcile.projects
      .find((p) => p.id === "proj-c13-other")
      ?.board.runs.find((r) => r.run === "orphan-term");
    expect(otherAfterScoped?.card_state).toBe("ABORTING");
    expect(otherAfterScoped?.cleanup.pending).toEqual(["other-stale-dir"]);

    const globalReconcile = await page.request.post(`${server.url}/api/af/reconcile`, {
      headers: authHeaders,
      data: { all: true },
    });
    expect(globalReconcile.status()).toBe(200);
    expect(await globalReconcile.json()).toMatchObject({ code: 0 });
    await expectHumanCall(["reconcile", "--all"]);
    const boardAfterAllReconcile = JSON.parse(
      readFileSync(join(server.afStateDir, "board.json"), "utf8"),
    ) as {
      projects: Array<{
        id: string;
        board: { runs: Array<{ run: string; card_state: string; cleanup: { pending: string[] } }> };
      }>;
    };
    const otherAfterAll = boardAfterAllReconcile.projects
      .find((p) => p.id === "proj-c13-other")
      ?.board.runs.find((r) => r.run === "orphan-term");
    expect(otherAfterAll?.card_state).toBe("CANCELLED");
    expect(otherAfterAll?.cleanup.pending).toEqual([]);

    const queuedCard = page.getByTestId("af-card-card:queued");
    await expect(queuedCard.getByTestId("af-card-state")).toHaveText("QUEUED");
    await expect(queuedCard.getByRole("button", { name: "시작", exact: true })).toHaveCount(0);
    await expect(queuedCard.getByTestId("af-action-restart")).toHaveCount(0);
    await queuedCard.getByTestId("af-action-abort").click();
    await expectHumanCall(["abort", "--request", queuedRequestId]);
    await expect(queuedCard.getByTestId("af-card-state")).toHaveText("CANCELLED");

    await page.getByTestId("af-action-new-task").click();

    const startDialog = page.getByTestId("af-start-dialog");
    await expect(startDialog).toBeVisible();
    await page.getByTestId("af-task-title-input").fill("작업 흐름 카드");
    await page.getByTestId("af-task-desc-input").fill("flow execution description");

    const [startRes] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname === "/api/af/start"),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(startRes.status()).toBe(200);
    await expect(startDialog).toBeHidden();
    const startEnvelope = (await startRes.json()) as {
      code: number;
      stdout: string;
      stderr: string;
      timedOut: boolean;
    };
    expect(startEnvelope).toMatchObject({ code: 0, timedOut: false });
    const { requested, origin, run } = JSON.parse(startEnvelope.stdout) as {
      requested: string;
      origin: string;
      run: string;
    };
    expect(requested).toMatch(/^[0-9a-f-]{36}$/);
    expect(origin).toBe(`desk:${requested}`);
    expect(run).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i);

    await expectHumanCall([
      "start",
      "--request-id",
      requested,
      "--origin",
      origin,
      "--host",
      C13_HOST_ID,
      "--title",
      "작업 흐름 카드",
      "--provider",
      "claude",
      "--composition",
      "core-stage1",
      "flow execution description",
    ]);

    const workingCard = page.getByTestId(`af-card-${origin}`);
    await expect(workingCard.getByTestId("af-card-state")).toHaveText("WORKING");

    const abortBtn = workingCard.getByTestId("af-action-abort");
    await expect(abortBtn).toBeVisible();

    const [abortRes] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname.startsWith("/api/af/abort")),
      abortBtn.click(),
    ]);
    expect(abortRes.status()).toBe(200);

    await expectHumanCall(["abort", "--run", run]);

    const cancelledCard = page.getByTestId(`af-card-${origin}`);
    await expect(cancelledCard.getByTestId("af-card-state")).toHaveText("CANCELLED");
    await expect(cancelledCard.getByTestId("af-action-restart")).toBeVisible();
  });

  test("일시정지 → 재개 흐름", async ({ page }) => {
    const repo = server.repo;

    seedE2eSnapshot({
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

    await openPage(page, "/projects/proj-pause-resume?tab=work");

    const card = page.getByTestId("af-card-card-p-r");
    await expect(card.getByTestId("af-card-state")).toHaveText("WORKING");

    const pauseBtn = card.getByTestId("af-action-pause");
    await expect(pauseBtn).toBeVisible();

    const [pauseRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/pause") && res.status() === 200),
      pauseBtn.click(),
    ]);
    expect(pauseRes.status()).toBe(200);

    await expectHumanCall(["pause", "--run", "run-pr"]);

    const pausedCard = page.getByTestId("af-card-card-p-r");
    await expect(pausedCard.getByTestId("af-card-state")).toHaveText("PAUSED");

    const resumeBtn = pausedCard.getByTestId("af-action-resume");
    await expect(resumeBtn).toBeVisible();

    const [resumeRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/resume") && res.status() === 200),
      resumeBtn.click(),
    ]);
    expect(resumeRes.status()).toBe(200);

    await expectHumanCall(["resume", "--run", "run-pr"]);
    await expect(card.getByTestId("af-card-state")).toHaveText("IDLE");
    await expect(resumeBtn).toHaveCount(0);
  });

  test("저장소 보류 → 해제 흐름 (취소 확인 다이얼로그 포함)", async ({ page }) => {
    const repo = server.repo;

    seedE2eSnapshot({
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

    await openPage(page, "/projects/proj-hold?tab=work");

    const holdTrigger = page.getByTestId("af-hold-button-cancel-trigger");
    await expect(holdTrigger).toBeVisible();
    await holdTrigger.click();

    const dialog = page.getByTestId("af-cancel-hold-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("저장소 작업 끝내기 · 잠금 확인")).toBeVisible();

    const confirmBtn = page.getByTestId("af-cancel-hold-confirm");
    const [holdRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/hold") && res.status() === 200),
      confirmBtn.click(),
    ]);
    expect(holdRes.status()).toBe(200);

    await expectHumanCall(["hold", "--cancel"]);

    const banner = page.getByTestId("af-hold-banner");
    await expect(banner).toBeVisible();
    await expect(banner.getByText("자동 작업 잠김 (작업 끝내기)")).toBeVisible();

    const clearBtn = page.getByTestId("af-hold-clear");
    await expect(clearBtn).toBeVisible();

    const [clearRes] = await Promise.all([
      page.waitForResponse((res) => res.url().includes("/api/af/hold") && res.status() === 200),
      clearBtn.click(),
    ]);
    expect(clearRes.status()).toBe(200);

    await expectHumanCall(["hold", "--clear"]);
    await expect(page.getByTestId("af-hold-banner")).toHaveCount(0);
    await expect(holdTrigger).toBeVisible();
  });

  test("설정 화면 데이터 폴더 경로 및 불일치 경고 표시", async ({ page }) => {
    seedE2eSnapshot({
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
    const decisionWorktree = join(repo, "wt", "decision");
    const approveArgv = ["continue", "--run", "run-app", "--approve", "approval-e2e"];
    const choicePrefix = [
      "decision",
      "answer",
      "--worktree",
      decisionWorktree,
      "--run",
      "run-decision",
      "--option",
    ];
    const legacyChoiceArgv = [...choicePrefix, "1", "--", "decision-e2e"];
    const choiceArgv = [...choicePrefix, "2", "--if-unanswered", "--", "decision-e2e"];
    const decisionId = "af:proj-inbox:card-needs-decision:question:0";

    const buildInboxSnapshot = (stateRoot: string) => ({
      schema: "af-board/1",
      state_root: stateRoot,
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
              {
                key: "card-needs-decision",
                origin: "card:card-needs-decision",
                title: "선택 필요 작업",
                provider: "claude",
                host: "host-1",
                request_id: "req-decision",
                run: "run-decision",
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
                    approval_id: "approval-e2e",
                    question: `승인 필요 작업\n${"승인 요청의 검토 내용\n".repeat(40)}`,
                    argv: approveArgv,
                  },
                ],
              },
              {
                run: "run-decision",
                desired: "live",
                intent_pending: false,
                origin: "card:card-needs-decision",
                request_id: "req-decision",
                attempt: null,
                waiting_on: "human_decision",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "NEEDS_YOU",
                worktree: decisionWorktree,
                actions: [
                  {
                    op: "decide",
                    decision: "decision-e2e",
                    question: "실행 방식을 선택하세요",
                    choices: [
                      {
                        label: "빠르게 실행",
                        value: "fast",
                        argv: legacyChoiceArgv,
                      },
                      { label: "안전하게 실행", value: "safe", argv: choiceArgv },
                    ],
                  },
                ],
              },
            ],
          },
        },
      ],
    });
    seedE2eSnapshot(buildInboxSnapshot("/var/af/state"));

    await page.setViewportSize({ width: 1100, height: 600 });
    await openPage(page, "/inbox");
    const inboxEntry = page.getByTestId(
      "af-inbox-entry-af:proj-inbox:card-needs-approval:approval:0",
    );
    await expect(inboxEntry).toBeVisible();
    await expect(inboxEntry.getByText("승인 필요 작업")).toBeVisible();

    const approveBtn = inboxEntry.getByTestId("af-inbox-approve");
    await expect(approveBtn).toBeVisible();
    await expect(approveBtn).toHaveText("작업 승인하기");

    const writesBeforeMismatch = requestedAfWrites(readAfCalls()).length;
    const [mismatchRes] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname === "/api/af/act"),
      approveBtn.click(),
    ]);
    expect(mismatchRes.status()).toBe(409);
    expect(await mismatchRes.json()).toMatchObject({ error: { code: "action_unavailable" } });
    expect(requestedAfWrites(readAfCalls())).toHaveLength(writesBeforeMismatch);
    await expect(inboxEntry).toBeVisible();

    seedE2eSnapshot(buildInboxSnapshot(server.afStateDir));
    await openPage(page, "/inbox");

    const decisionEntry = page.getByTestId(`af-inbox-entry-${decisionId}`);
    await expect(decisionEntry).toBeVisible();
    await expect(decisionEntry).not.toBeInViewport();
    await expect(decisionEntry.getByText("실행 방식을 선택하세요")).toBeVisible();
    const snapshotGate = Promise.withResolvers<void>();
    const snapshotRequested = page.waitForRequest("**/api/snapshot");
    const waiting = page.getByTestId("initial-connection");
    await page.route("**/api/snapshot", async (route) => {
      await snapshotGate.promise;
      await route.continue();
    });
    try {
      await page.goto(new URL(`/inbox?item=${encodeURIComponent(decisionId)}`, page.url()).href);
      await snapshotRequested;
      await expect(waiting.getByRole("status")).toHaveText(
        /^(서버에 연결하고 있습니다|Connecting to the server)$/,
      );
      await expect(decisionEntry).toHaveCount(0);
      await expect(approveBtn).toHaveCount(0);
    } finally {
      snapshotGate.resolve();
    }
    await expect(waiting).toHaveCount(0);
    await expect(page.locator('[data-focused="true"]')).toContainText("실행 방식을 선택하세요");
    await expect(decisionEntry).toBeInViewport();

    await expect(approveBtn).toBeVisible();
    await expect(approveBtn).toHaveText("작업 승인하기");

    const [actRes] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname === "/api/af/act"),
      approveBtn.click(),
    ]);
    expect(actRes.status()).toBe(200);

    await expectHumanCall(approveArgv);
    await expect(inboxEntry).toHaveCount(0);
    await expect(decisionEntry).toBeVisible();

    const [legacyRes] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname === "/api/af/act"),
      decisionEntry.getByRole("button", { name: "빠르게 실행" }).click(),
    ]);
    expect(legacyRes.status()).toBe(409);
    expect(await legacyRes.json()).toMatchObject({ error: { code: "action_unavailable" } });
    expect(
      readAfCalls().filter((call) => call.kind === "write" && call.argv[0] === "decision"),
    ).toEqual([]);
    await expect(decisionEntry).toBeVisible();

    const [decisionRes] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname === "/api/af/act"),
      decisionEntry.getByRole("button", { name: "안전하게 실행" }).click(),
    ]);
    expect(decisionRes.status()).toBe(200);
    expect(decisionRes.request().postDataJSON()).toEqual({
      project: "proj-inbox",
      run: "run-decision",
      op: "decide",
      index: 0,
      action_key: expect.any(String),
      choice: "안전하게 실행",
      choice_key: expect.any(String),
    });
    await expectHumanCall(choiceArgv);
    expect(
      readAfCalls().filter((call) => call.kind === "write" && call.argv[0] === "decision"),
    ).toHaveLength(1);
    await expect(decisionEntry).toHaveCount(0);
  });

  test("INBOX shows its loading state while the conflicts list is pending", async ({ page }) => {
    seedE2eSnapshot({ schema: "af-board/1", state_root: server.afStateDir, projects: [] });
    const traffic = await proxyPageTraffic(() => server.url);
    try {
      await page.goto(traffic.proxy.rewriteUrl(server.launchUrl));
      const setup = await page.request.post(`${traffic.proxy.origin}/api/setup/complete`, {
        data: {},
      });
      expect(setup.ok()).toBe(true);
      const conflictsGate = Promise.withResolvers<void>();
      const request = page.waitForRequest("**/api/conflicts");
      const response = page.waitForResponse("**/api/conflicts");
      traffic.onPageRequest("/api/conflicts", async () => {
        await conflictsGate.promise;
        return undefined;
      });
      const loading = page.getByRole("status", {
        name: /^(확인 항목 불러오는 중|Loading confirmations)$/,
      });
      try {
        await page.goto(new URL("/inbox", traffic.proxy.origin).href);
        await request;
        await expect(page.getByTestId("initial-connection")).toHaveCount(0);
        await expect(loading).toBeVisible();
        await expect(loading).toHaveAttribute("aria-busy", "true");
      } finally {
        conflictsGate.resolve();
      }
      expect((await response).status()).toBe(200);
      await expect(loading).toHaveCount(0);
    } finally {
      await traffic.proxy.close();
    }
  });
});
