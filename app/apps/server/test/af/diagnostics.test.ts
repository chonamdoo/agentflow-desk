import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfDiagnosticsTracker, classifyCancellationStage } from "../../src/af/diagnostics";
import type { AfBoardAllSnapshot, AfBoardProjectBoard } from "../../src/af/projection-db";
import { FileDiagnosticDraftStore } from "../../src/services/diagnostics/draft-store";

const tempDirs: string[] = [];

function makeTempDir(prefix = "afdesk-77-"): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function makeBoard(overrides?: {
  runs?: AfBoardProjectBoard["runs"];
  requests?: AfBoardProjectBoard["requests"];
  cards?: AfBoardProjectBoard["cards"];
}): AfBoardProjectBoard {
  return {
    schema: "af-board/1",
    runs: overrides?.runs ?? [],
    requests: overrides?.requests ?? [],
    cards: overrides?.cards ?? [],
  };
}

function makeAllSnapshot(
  projectBoard: AfBoardProjectBoard,
  projectId = "proj-1",
): AfBoardAllSnapshot {
  return {
    schema: "af-board/1",
    projects: [
      {
        id: projectId,
        path: `/tmp/repos/${projectId}`,
        kit: {
          version: "0.2.0",
          digest: "sha256:aaa",
          capabilities: [],
          differs_from_machine: false,
        },
        board: projectBoard,
      },
    ],
  };
}

function makeRun(
  overrides?: Partial<AfBoardProjectBoard["runs"][number]>,
): AfBoardProjectBoard["runs"][number] {
  return {
    run: "run-1",
    desired: "live",
    intent_pending: false,
    origin: "card:c-1",
    request_id: "11111111-1111-4111-8111-111111111111",
    attempt: { task: "t1", n: 1 },
    waiting_on: "none",
    scope: { frozen: false, leaves: [] },
    cleanup: { pending: [], recovery: [] },
    lock: { held: false },
    card_state: "WORKING",
    actions: [],
    waiting: { kind: "none", since: 0, retry_at: null, retries: 0, argv: null },
    ...overrides,
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("Desk #77 Core-vs-Desk cancellation diagnostics", () => {
  it("classifies all 5 Core cancellation stages from af-board/1 without reading ledgers", () => {
    const target = {
      projectId: "proj-1",
      runId: "run-1",
      requestId: "11111111-1111-4111-8111-111111111111",
      origin: "card:c-1",
    };

    expect(classifyCancellationStage(makeBoard({ runs: [makeRun()] }), target).stage).toBe(
      "not_accepted",
    );
    expect(
      classifyCancellationStage(
        makeBoard({ runs: [makeRun({ intent_pending: true, card_state: "ABORTING" })] }),
        target,
      ).stage,
    ).toBe("accepted_not_promoted");
    expect(
      classifyCancellationStage(
        makeBoard({
          runs: [
            makeRun({
              desired: "aborted",
              intent_pending: false,
              cleanup: { pending: ["rmdir"], recovery: [] },
              card_state: "ABORTING",
            }),
          ],
        }),
        target,
      ).stage,
    ).toBe("promoted_cleaning");
    expect(
      classifyCancellationStage(
        makeBoard({
          runs: [makeRun({ desired: "aborted", intent_pending: false, card_state: "CANCELLED" })],
        }),
        target,
      ).stage,
    ).toBe("cleanup_done");
    expect(
      classifyCancellationStage(
        makeBoard({
          runs: [],
          requests: [
            {
              request_id: "11111111-1111-4111-8111-111111111111",
              origin: "card:c-1",
              run: null,
              title: "Cancelled start",
              provider: "fake",
              state: "cancelled",
              cleanup: { pending: [], recovery: [] },
            },
          ],
          cards: [
            {
              key: "card:c-1",
              origin: "card:c-1",
              title: "Cancelled start",
              provider: "fake",
              host: "h1",
              request_id: "11111111-1111-4111-8111-111111111111",
              run: null,
              card_state: "CANCELLED",
            },
          ],
        }),
        { projectId: "proj-1", requestId: "11111111-1111-4111-8111-111111111111" },
      ).stage,
    ).toBe("cancelled_before_start");
  });

  it("measures monotonic button->af->board->UI render stages independently of wall-clock jumps", async () => {
    let monoMs = 1_000;
    const tracker = new AfDiagnosticsTracker({ monoNow: () => monoMs, uiDeadlineMs: 2_000 });
    const target = { projectId: "proj-1", runId: "run-1" };

    const dateSpy = vi.spyOn(Date, "now").mockReturnValue(1_800_000_000_000);
    const press = tracker.recordButtonPress(target, "abort-run");
    expect(press).not.toBeNull();

    dateSpy.mockReturnValue(1_800_003_600_000);
    monoMs += 42;
    tracker.recordAfCommandResult(target, {
      op: "abort-run",
      code: 0,
      timedOut: false,
      buttonPressedMono: press?.buttonPressedMono,
    });

    monoMs += 115;
    const abortingBoard = makeBoard({
      runs: [
        makeRun({
          desired: "aborted",
          cleanup: { pending: ["rmdir"], recovery: [] },
          card_state: "ABORTING",
        }),
      ],
    });
    tracker.onProjectorSnapshot(makeAllSnapshot(abortingBoard), {
      source: "watch",
      watchNotifiedAtMono: monoMs - 15,
      boardObservedAtMono: monoMs,
    });

    monoMs += 20;
    tracker.recordUiRender({
      projectId: "proj-1",
      runId: "run-1",
      uiCardState: "ABORTING",
      boardSnapshotToUiRenderMs: 18,
    });

    const report = await tracker.compareWithFreshBoard(
      { projectId: "proj-1", runId: "run-1", triggerSource: "ui_button", uiCardState: "ABORTING" },
      async () => ({
        code: 0,
        stdout: JSON.stringify(abortingBoard),
        stderr: "",
        timedOut: false,
      }),
      "/tmp/repos/proj-1",
    );

    expect(report.stage).toBe("promoted_cleaning");
    expect(report.verdict).toBe("normal_display");
    expect(report.verdictLabel).toBe("정상 표시");
    expect(report.timings.buttonToAfResponseMs).toBe(42);
    expect(report.timings.afResponseToBoardSnapshotMs).toBe(115);
    expect(report.timings.watchNotifiedAtObserved).toBe(true);
    expect(report.timings.watchToBoardSnapshotMs).toBe(15);
    expect(report.timings.boardSnapshotToUiRenderMs).toBe(18);
    expect(report.deskDraftsCreated).toBe(0);
    expect(report.coreDraftsCreated).toBe(0);
  });

  it("distinguishes accepted-not-promoted (0 drafts), cancelled vs WORKING past deadline (1 Desk draft, 0 Core), Core not accepted, and lost clues", async () => {
    let monoMs = 5_000;
    const home = makeTempDir("afdesk-77-drafts-");
    const store = new FileDiagnosticDraftStore(home);
    const tracker = new AfDiagnosticsTracker({
      monoNow: () => monoMs,
      uiDeadlineMs: 2_000,
      draftSink: store,
    });

    const acceptedNotPromoted = makeBoard({
      runs: [
        makeRun({
          run: "run-accept",
          intent_pending: true,
          desired: "live",
          card_state: "ABORTING",
        }),
      ],
    });
    tracker.onProjectorSnapshot(makeAllSnapshot(acceptedNotPromoted), {
      source: "watch",
      watchNotifiedAtMono: monoMs,
      boardObservedAtMono: monoMs,
    });
    const acceptedReport = await tracker.compareWithFreshBoard(
      {
        projectId: "proj-1",
        runId: "run-accept",
        triggerSource: "ui_button",
        uiCardState: "ABORTING",
      },
      async () => ({
        code: 0,
        stdout: JSON.stringify(acceptedNotPromoted),
        stderr: "",
        timedOut: false,
      }),
      "/tmp/repos/proj-1",
    );
    expect(acceptedReport.stage).toBe("accepted_not_promoted");
    expect(acceptedReport.stageLabel).toBe("접수·미승격");
    expect(acceptedReport.verdict).toBe("normal_display");
    expect(acceptedReport.deskDraftsCreated).toBe(0);
    expect(acceptedReport.coreDraftsCreated).toBe(0);
    expect(tracker.getState().summary).toEqual({ deskDrafts: 0, coreDrafts: 0 });

    const cancelledBoard = makeBoard({
      runs: [
        makeRun({
          run: "run-stale",
          request_id: "22222222-2222-4222-8222-222222222222",
          origin: "card:c-stale",
          desired: "aborted",
          card_state: "CANCELLED",
        }),
      ],
    });
    tracker.onProjectorSnapshot(makeAllSnapshot(cancelledBoard), {
      source: "watch",
      watchNotifiedAtMono: monoMs,
      boardObservedAtMono: monoMs,
    });
    monoMs += 2_500;
    const staleUiReport = await tracker.compareWithFreshBoard(
      {
        projectId: "proj-1",
        runId: "run-stale",
        triggerSource: "ui_button",
        uiCardState: "WORKING",
      },
      async () => ({
        code: 0,
        stdout: JSON.stringify(cancelledBoard),
        stderr: "",
        timedOut: false,
      }),
      "/tmp/repos/proj-1",
    );
    expect(staleUiReport.stage).toBe("cleanup_done");
    expect(staleUiReport.verdict).toBe("desk_display_delayed");
    expect(staleUiReport.verdictLabel).toBe("Desk 표시 지연");
    expect(staleUiReport.deskDraftsCreated).toBe(1);
    expect(staleUiReport.coreDraftsCreated).toBe(0);
    expect(staleUiReport.draft?.target).toBe("desk");
    expect(tracker.getState().summary).toEqual({ deskDrafts: 1, coreDrafts: 0 });
    expect(existsSync(join(home, "af-diagnostic-drafts.json"))).toBe(true);
    const savedDrafts = JSON.parse(
      readFileSync(join(home, "af-diagnostic-drafts.json"), "utf8"),
    ) as Array<{
      target: string;
      reasonCode: string;
      runId: string;
    }>;
    expect(savedDrafts).toHaveLength(1);
    expect(savedDrafts[0]).toMatchObject({
      target: "desk",
      reasonCode: "board_cancelled_ui_stale",
      runId: "run-stale",
    });

    const notAcceptedBoard = makeBoard({
      runs: [
        makeRun({
          run: "run-core-miss",
          request_id: "33333333-3333-4333-8333-333333333333",
          origin: "card:c-miss",
        }),
      ],
    });
    tracker.recordAfCommandResult(
      { projectId: "proj-1", runId: "run-core-miss" },
      { op: "abort-run", code: 2, timedOut: false, buttonPressedMono: monoMs - 20 },
    );
    const coreMissReport = await tracker.compareWithFreshBoard(
      {
        projectId: "proj-1",
        runId: "run-core-miss",
        triggerSource: "ui_button",
        uiCardState: "WORKING",
      },
      async () => ({
        code: 0,
        stdout: JSON.stringify(notAcceptedBoard),
        stderr: "",
        timedOut: false,
      }),
      "/tmp/repos/proj-1",
    );
    expect(coreMissReport.stage).toBe("not_accepted");
    expect(coreMissReport.verdict).toBe("core_not_reflected");
    expect(coreMissReport.verdictLabel).toBe("Core 미반영");
    expect(coreMissReport.deskDraftsCreated).toBe(0);
    expect(coreMissReport.coreDraftsCreated).toBe(0);

    const lostClueReport = await tracker.compareWithFreshBoard(
      { projectId: "proj-1", runId: "run-missing", uiCardState: "WORKING" },
      async () => ({
        code: 0,
        stdout: JSON.stringify(makeBoard()),
        stderr: "",
        timedOut: false,
      }),
      "/tmp/repos/proj-1",
    );
    expect(lostClueReport.verdict).toBe("insufficient_evidence");
    expect(lostClueReport.verdictLabel).toBe("근거 부족");
    expect(lostClueReport.deskDraftsCreated).toBe(0);
    expect(tracker.getState().summary.deskDrafts).toBe(1);
  });
});
