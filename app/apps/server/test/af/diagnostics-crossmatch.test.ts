import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { AfDiagnosticsTracker } from "../../src/af/diagnostics";
import {
  type AfBoardProjectBoard,
  ProjectionDb,
  projectionDbPath,
} from "../../src/af/projection-db";
import { afRoutes } from "../../src/routes/af";
import { afDiagnosticsRoutes } from "../../src/routes/af-diagnostics";
import { FileDiagnosticDraftStore } from "../../src/services/diagnostics/draft-store";

const tempDirs: string[] = [];

function makeTempDir(prefix = "afdesk-77-cross-"): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("Desk #77 cross-identifier matching and start isolation", () => {
  it("cross-matches card abort by origin when comparing by runId, and never flags running start cards", async () => {
    const home = makeTempDir();
    const db = new ProjectionDb(projectionDbPath(home));
    const tracker = new AfDiagnosticsTracker({ draftSink: new FileDiagnosticDraftStore(home) });

    const runningBoard: AfBoardProjectBoard = {
      schema: "af-board/1",
      runs: [
        {
          run: "run-99",
          desired: "live",
          intent_pending: false,
          origin: "card:c-99",
          request_id: "11111111-1111-4111-8111-111111111111",
          attempt: { task: "t1", n: 1 },
          waiting_on: "none",
          scope: { frozen: false, leaves: [] },
          cleanup: { pending: [], recovery: [] },
          lock: { held: false },
          card_state: "WORKING",
          worktree: join(home, "wt-99"),
          actions: [],
          waiting: { kind: "none", since: 0, retry_at: null, retries: 0, argv: null },
        },
      ],
      requests: [],
      cards: [
        {
          key: "card:c-99",
          origin: "card:c-99",
          title: "Running card",
          provider: "fake",
          host: "h1",
          request_id: "11111111-1111-4111-8111-111111111111",
          run: "run-99",
          card_state: "WORKING",
        },
      ],
    };
    db.applySnapshot({
      schema: "af-board/1",
      projects: [{ id: "proj-1", path: "/tmp/proj-1", kit: null, board: runningBoard }],
    });

    const invoke = async (call: { argv: string[]; onLine?: (line: string) => void }) => {
      if (call.argv[0] === "status") {
        return { code: 0, stdout: JSON.stringify(runningBoard), stderr: "", timedOut: false };
      }
      if (call.argv[0] === "start") {
        const reqIdx = call.argv.indexOf("--request-id");
        const origIdx = call.argv.indexOf("--origin");
        const receipt = JSON.stringify({
          requested: reqIdx >= 0 ? call.argv[reqIdx + 1] : "11111111-1111-4111-8111-111111111111",
          origin: origIdx >= 0 ? call.argv[origIdx + 1] : "card:c-99",
          run: "run-99",
        });
        call.onLine?.(receipt);
        return { code: 0, stdout: receipt, stderr: "", timedOut: false };
      }
      return { code: 0, stdout: JSON.stringify({ accepted: true }), stderr: "", timedOut: false };
    };

    const routeApp = afRoutes({
      af: invoke,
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
      af: invoke,
      homeDir: home,
      getProjectionDb: () => db,
    });

    const startRes = await routeApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        card: "c-99",
        title: "Running card",
        provider: "claude",
        task: "Do work",
        composition: "dev@1",
      }),
    });
    expect(startRes.status).toBe(200);

    const healthyCompare = await diagApp.request("/compare", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ projectId: "proj-1", runId: "run-99", uiCardState: "WORKING" }),
    });
    expect(healthyCompare.status).toBe(200);
    expect(await healthyCompare.json()).toMatchObject({
      stage: "not_accepted",
      verdict: "insufficient_evidence",
      reasonCode: "no_cancel_signal",
      deskDraftsCreated: 0,
    });

    const abortCardRes = await routeApp.request("/af/abort", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", card: "c-99" }),
    });
    expect(abortCardRes.status).toBe(200);

    const missedCompare = await diagApp.request("/compare", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ projectId: "proj-1", runId: "run-99", uiCardState: "WORKING" }),
    });
    expect(missedCompare.status).toBe(200);
    expect(await missedCompare.json()).toMatchObject({
      triggerSource: "ui_button",
      stage: "not_accepted",
      verdict: "core_not_reflected",
      reasonCode: "core_cancel_not_accepted",
    });

    db.close();
  });
});
