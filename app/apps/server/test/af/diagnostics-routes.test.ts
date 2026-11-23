import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { startServer } from "../../src";
import { AfDiagnosticsTracker } from "../../src/af/diagnostics";
import {
  type AfBoardAllSnapshot,
  type AfBoardProjectBoard,
  ProjectionDb,
  projectionDbPath,
} from "../../src/af/projection-db";
import { afRoutes } from "../../src/routes/af";
import { afDiagnosticsRoutes } from "../../src/routes/af-diagnostics";
import { FileDiagnosticDraftStore } from "../../src/services/diagnostics/draft-store";

const tempDirs: string[] = [];

function makeTempDir(prefix = "afdesk-77-rt-"): string {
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
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("Desk #77 diagnostic HTTP routes and regression guards", () => {
  it("disabling diagnostics leaves af commands, board calls, and responses identical and emits 0 drafts", async () => {
    const home = makeTempDir("afdesk-77-disabled-");
    const store = new FileDiagnosticDraftStore(home);
    const tracker = new AfDiagnosticsTracker({ enabled: true, draftSink: store });
    const invocations: Array<{ argv: string[]; cwd: string }> = [];

    const cancelledBoard = makeBoard({
      runs: [makeRun({ desired: "aborted", card_state: "CANCELLED" })],
    });
    const fakeInvoke = async (call: { argv: string[]; cwd: string }) => {
      invocations.push({ argv: [...call.argv], cwd: call.cwd });
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(cancelledBoard), stderr: "", timedOut: false };
      }
      return { code: 0, stdout: JSON.stringify({ accepted: true }), stderr: "", timedOut: false };
    };

    const routeApp = afRoutes({
      af: fakeInvoke,
      projection: {
        isReady: () => true,
        getProjects: () => [{ id: "proj-1", path: "/tmp/proj-1" }],
        getRun: () => undefined,
      },
      hostId: "h1",
      homeDir: home,
      diagnostics: tracker,
    });
    const diagApp = afDiagnosticsRoutes({
      diagnostics: tracker,
      af: fakeInvoke,
      homeDir: home,
      getProjectionDb: () => null,
    });

    const onAbortRes = await routeApp.request("/af/abort-run", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", run: "run-1" }),
    });
    expect(onAbortRes.status).toBe(200);
    const onBody = await onAbortRes.json();

    const toggleOff = await diagApp.request("/toggle", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ enabled: false }),
    });
    expect(toggleOff.status).toBe(200);
    expect(await toggleOff.json()).toEqual({ enabled: false });

    const offAbortRes = await routeApp.request("/af/abort-run", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", run: "run-1" }),
    });
    expect(offAbortRes.status).toBe(200);
    expect(await offAbortRes.json()).toEqual(onBody);
    expect(invocations).toEqual([
      { argv: ["abort", "--run", "run-1"], cwd: "/tmp/proj-1" },
      { argv: ["abort", "--run", "run-1"], cwd: "/tmp/proj-1" },
    ]);

    const disabledCompare = await diagApp.request("/compare", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ projectId: "proj-1", runId: "run-1", uiCardState: "WORKING" }),
    });
    expect(disabledCompare.status).toBe(200);
    expect(await disabledCompare.json()).toMatchObject({
      enabled: false,
      deskDraftsCreated: 0,
      coreDraftsCreated: 0,
    });
    expect(invocations).toHaveLength(2);
    expect(existsSync(join(home, "af-diagnostic-drafts.json"))).toBe(false);
    expect(tracker.getState().summary).toEqual({ deskDrafts: 0, coreDrafts: 0 });
  });

  it("integrates with live startServer HTTP routes using cwd status --board without --project flag injection", async () => {
    const home = makeTempDir("afdesk-77-srv-");
    const repoDir = join(home, "repo-1");
    mkdirSync(repoDir, { recursive: true });
    const db = new ProjectionDb(projectionDbPath(home));
    const initialSnap: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        {
          id: "proj-srv",
          path: repoDir,
          kit: {
            version: "0.2.0",
            digest: "sha256:aaa",
            capabilities: [],
            differs_from_machine: false,
          },
          board: makeBoard({
            runs: [
              makeRun({ run: "run-srv", card_state: "WORKING", worktree: join(home, "wt-srv") }),
            ],
            cards: [
              {
                key: "card:c-1",
                origin: "card:c-1",
                title: "Server integration",
                provider: "fake",
                host: "h-srv",
                request_id: "11111111-1111-4111-8111-111111111111",
                run: "run-srv",
                card_state: "WORKING",
              },
            ],
          }),
        },
      ],
    };
    db.applySnapshot(initialSnap);
    let currentBoard = initialSnap.projects[0]?.board;
    const statusCalls: Array<{ argv: string[]; cwd: string }> = [];

    const token = "b".repeat(64);
    const server = await startServer({
      port: 0,
      dataDir: home,
      token,
      runner: false,
      secrets: "memory",
      hostId: "h-srv",
      checkSetupOnStart: false,
      projectionDb: db,
      afInvoker: async (call: { argv: string[]; cwd: string }) => {
        if (call.argv[0] === "status" && call.argv.includes("--board")) {
          statusCalls.push({ argv: [...call.argv], cwd: call.cwd });
          return {
            code: 0,
            stdout: JSON.stringify(
              call.argv.includes("--all")
                ? {
                    schema: "af-board/1",
                    projects: [{ ...initialSnap.projects[0], board: currentBoard }],
                  }
                : currentBoard,
            ),
            stderr: "",
            timedOut: false,
          };
        }
        if (call.argv.includes("--watch")) {
          return new Promise(() => {});
        }
        if (call.argv[0] === "abort") {
          currentBoard = makeBoard({
            runs: [makeRun({ run: "run-srv", desired: "aborted", card_state: "CANCELLED" })],
            cards: [
              {
                key: "card:c-1",
                origin: "card:c-1",
                title: "Server integration",
                provider: "fake",
                host: "h-srv",
                request_id: "11111111-1111-4111-8111-111111111111",
                run: "run-srv",
                card_state: "CANCELLED",
              },
            ],
          });
          return {
            code: 0,
            stdout: JSON.stringify({ accepted: true }),
            stderr: "",
            timedOut: false,
          };
        }
        return { code: 0, stdout: "{}", stderr: "", timedOut: false };
      },
    });

    try {
      const headers = { authorization: `Bearer ${token}`, "content-type": "application/json" };
      const injectedCompare = await fetch(`${server.url}/api/af/diagnostics/compare`, {
        method: "POST",
        headers,
        body: JSON.stringify({
          projectId: "--help",
          runId: "run-srv",
          uiCardState: "WORKING",
        }),
      });
      expect(injectedCompare.status).toBe(400);

      const abortRes = await fetch(`${server.url}/api/af/abort-run`, {
        method: "POST",
        headers,
        body: JSON.stringify({ project: "proj-srv", run: "run-srv" }),
      });
      expect(abortRes.status).toBe(200);

      await new Promise((resolve) => setTimeout(resolve, 25));
      const compareRes = await fetch(`${server.url}/api/af/diagnostics/compare`, {
        method: "POST",
        headers,
        body: JSON.stringify({
          projectId: "proj-srv",
          runId: "run-srv",
          triggerSource: "ui_button",
          uiCardState: "WORKING",
          uiDeadlineMs: 10,
        }),
      });
      expect(compareRes.status).toBe(200);
      expect(await compareRes.json()).toMatchObject({
        stage: "cleanup_done",
        verdict: "desk_display_delayed",
        deskDraftsCreated: 1,
        coreDraftsCreated: 0,
      });
      expect(
        statusCalls.some(
          (c) =>
            c.cwd === repoDir &&
            c.argv.length === 2 &&
            c.argv[0] === "status" &&
            c.argv[1] === "--board",
        ),
      ).toBe(true);
      expect(statusCalls.some((c) => c.argv.includes("--project"))).toBe(false);
    } finally {
      await server.close();
      db.close();
    }
  });
});
