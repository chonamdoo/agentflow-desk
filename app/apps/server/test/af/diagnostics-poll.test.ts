import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DEFAULT_UI_REFLECT_DEADLINE_MS } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfDiagnosticsTracker } from "../../src/af/diagnostics";
import {
  type AfBoardAllSnapshot,
  type AfBoardProjectBoard,
  ProjectionDb,
  projectionDbPath,
} from "../../src/af/projection-db";
import { Projector, type ProjectorCall, type ProjectorResult } from "../../src/af/projector";

const tempDirs: string[] = [];

function makeTempDir(prefix = "afdesk-77-poll-"): string {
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
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("Desk #77 poll recovery and C4 convergence separation", () => {
  it("handles terminal-only cancel when watch misses event and C4 10s poll heals snapshot (leaves watch timestamp unobserved)", async () => {
    vi.useFakeTimers();
    let monoMs = 100;
    const home = makeTempDir("afdesk-77-poll-");
    const db = new ProjectionDb(projectionDbPath(home));
    const tracker = new AfDiagnosticsTracker({ monoNow: () => monoMs, uiDeadlineMs: 2_000 });

    let currentSnap = makeAllSnapshot(makeBoard({ runs: [makeRun({ card_state: "WORKING" })] }));
    const invoke = async (call: ProjectorCall): Promise<ProjectorResult> => {
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(currentSnap), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    };

    const projector = new Projector({
      db,
      invoke,
      watch: () => ({
        result: new Promise<ProjectorResult>(() => {}),
        stop: () => {},
      }),
      cwd: home,
      monoNow: () => monoMs,
      onSnapshot: (snap, meta) => tracker.onProjectorSnapshot(snap, meta),
    });

    await projector.start();
    currentSnap = makeAllSnapshot(
      makeBoard({
        runs: [makeRun({ desired: "aborted", card_state: "CANCELLED" })],
      }),
    );

    monoMs += 10_000;
    await vi.advanceTimersByTimeAsync(10_000);
    await Promise.resolve();

    monoMs += 2_500;
    const report = await tracker.compareWithFreshBoard(
      { projectId: "proj-1", runId: "run-1", triggerSource: "terminal", uiCardState: "WORKING" },
      async () => ({
        code: 0,
        stdout: JSON.stringify(currentSnap.projects[0]?.board),
        stderr: "",
        timedOut: false,
      }),
      home,
    );

    expect(report.triggerSource).toBe("terminal");
    expect(report.timings.buttonToAfResponseMs).toBeNull();
    expect(report.timings.observationSource).toBe("poll");
    expect(report.timings.watchNotifiedAtObserved).toBe(false);
    expect(report.timings.watchToBoardSnapshotMs).toBeNull();
    expect(report.verdict).toBe("desk_display_delayed");
    expect(report.deskDraftsCreated).toBe(1);
    expect(report.coreDraftsCreated).toBe(0);

    projector.stop();
    db.close();
  });

  it("separates UI reflect deadline (2s) from M1 C4 30s cleanup convergence criteria", async () => {
    expect(DEFAULT_UI_REFLECT_DEADLINE_MS).toBe(2_000);
    expect(DEFAULT_UI_REFLECT_DEADLINE_MS).toBeLessThan(30_000);

    let monoMs = 1_000;
    const tracker = new AfDiagnosticsTracker({ monoNow: () => monoMs, uiDeadlineMs: 2_000 });
    const abortingBoard = makeBoard({
      runs: [
        makeRun({
          run: "run-cleaning",
          desired: "aborted",
          cleanup: { pending: ["rmdir"], recovery: [] },
          card_state: "ABORTING",
        }),
      ],
    });
    tracker.onProjectorSnapshot(makeAllSnapshot(abortingBoard), {
      source: "watch",
      watchNotifiedAtMono: monoMs,
      boardObservedAtMono: monoMs,
    });

    monoMs += 20_000;
    const whileCleaning = await tracker.compareWithFreshBoard(
      {
        projectId: "proj-1",
        runId: "run-cleaning",
        triggerSource: "ui_button",
        uiCardState: "ABORTING",
      },
      async () => ({ code: 0, stdout: JSON.stringify(abortingBoard), stderr: "", timedOut: false }),
      "/tmp",
    );
    expect(whileCleaning.stage).toBe("promoted_cleaning");
    expect(whileCleaning.verdict).toBe("normal_display");
    expect(whileCleaning.deskDraftsCreated).toBe(0);

    const lateUiReport = await tracker.compareWithFreshBoard(
      {
        projectId: "proj-1",
        runId: "run-cleaning",
        triggerSource: "ui_button",
        uiCardState: "CANCELLED",
        boardSnapshotToUiRenderMs: 2_500,
      },
      async () => ({
        code: 0,
        stdout: JSON.stringify(
          makeBoard({
            runs: [makeRun({ run: "run-cleaning", desired: "aborted", card_state: "CANCELLED" })],
          }),
        ),
        stderr: "",
        timedOut: false,
      }),
      "/tmp",
    );
    expect(lateUiReport.verdict).toBe("desk_display_delayed");
    expect(lateUiReport.deskDraftsCreated).toBe(1);
  });

  it("updates observation attribution when ABORTING came from watch and CANCELLED heals via poll, and ignores startup historical CANCELLED", () => {
    let mono = 1000;
    const tracker = new AfDiagnosticsTracker({ monoNow: () => mono });

    tracker.onProjectorSnapshot(
      {
        schema: "af-board/1",
        projects: [
          {
            id: "proj-1",
            path: "/tmp/proj-1",
            board: makeBoard({
              runs: [makeRun({ run: "run-old", desired: "aborted", card_state: "CANCELLED" })],
            }),
          },
        ],
      },
      { source: "startup", boardObservedAtMono: 1000, watchNotifiedAtMono: null },
    );
    expect(tracker.getState().traces).toHaveLength(0);

    mono = 1100;
    tracker.onProjectorSnapshot(
      {
        schema: "af-board/1",
        projects: [
          {
            id: "proj-1",
            path: "/tmp/proj-1",
            board: makeBoard({
              runs: [
                makeRun({
                  run: "run-live",
                  desired: "aborted",
                  card_state: "ABORTING",
                  cleanup: { pending: ["workers"], recovery: [] },
                }),
              ],
            }),
          },
        ],
      },
      { source: "watch", boardObservedAtMono: 1100, watchNotifiedAtMono: 1080 },
    );
    expect(tracker.getState().traces[0]?.timings).toMatchObject({
      observationSource: "watch",
      watchNotifiedAtObserved: true,
      watchToBoardSnapshotMs: 20,
    });

    mono = 11_100;
    tracker.onProjectorSnapshot(
      {
        schema: "af-board/1",
        projects: [
          {
            id: "proj-1",
            path: "/tmp/proj-1",
            board: makeBoard({
              runs: [makeRun({ run: "run-live", desired: "aborted", card_state: "CANCELLED" })],
            }),
          },
        ],
      },
      { source: "poll", boardObservedAtMono: 11_100, watchNotifiedAtMono: null },
    );
    expect(tracker.getState().traces[0]?.timings).toMatchObject({
      observationSource: "poll",
      watchNotifiedAtObserved: false,
      watchToBoardSnapshotMs: null,
    });
  });
});
