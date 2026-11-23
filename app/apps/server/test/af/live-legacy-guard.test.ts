import { expect, it } from "vitest";
import { createLiveAfLegacyGuard } from "../../src";
import { ProjectionDb } from "../../src/af/projection-db";

it("verifies createLiveAfLegacyGuard checks a hosted worker and ignores diagnostic leaves", async () => {
  const customDb = new ProjectionDb(":memory:");
  customDb.applySnapshot({
    schema: "af-board/1",
    state_root: "/var/af/state",
    projects: [
      {
        id: "p-guard",
        path: "/work/p-guard",
        kit: { version: "0.2.0", digest: "test", capabilities: [], differs_from_machine: false },
        board: {
          cards: [
            {
              key: "run:run-control-only",
              origin: null,
              title: "Run Control Only",
              provider: "codex",
              host: "host-1",
              request_id: null,
              run: "run-control-only",
              card_state: "WORKING",
            },
            {
              key: "run:run-control-pid",
              origin: null,
              title: "Run Control PID",
              provider: "codex",
              host: "host-1",
              request_id: null,
              run: "run-control-pid",
              card_state: "WORKING",
            },
            {
              key: "run:run-with-worker",
              origin: null,
              title: "Run With Worker",
              provider: "codex",
              host: "host-1",
              request_id: null,
              run: "run-with-worker",
              card_state: "WORKING",
            },
          ],
          runs: [
            {
              run: "run-control-only",
              worktree: "/tmp/p1/wt/run-control-only",
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              card_state: "WORKING",
              scope: {
                frozen: false,
                leaves: [{ leaf: "control", members: 1, supervisor_alive: true }],
              },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
            },
            {
              run: "run-control-pid",
              worktree: "/tmp/p1/wt/run-control-pid",
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              card_state: "WORKING",
              scope: {
                frozen: false,
                leaves: [
                  { leaf: "control-4321", members: 1, supervisor_alive: true },
                  { leaf: "verify-1", members: 1, supervisor_alive: true },
                ],
              },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
            },
            {
              run: "run-with-worker",
              worktree: "/tmp/p1/wt/run-with-worker",
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              card_state: "WORKING",
              scope: {
                frozen: false,
                leaves: [
                  { leaf: "control", members: 1, supervisor_alive: true },
                  { leaf: "verify-2", members: 1, supervisor_alive: true },
                ],
              },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
            },
          ],
        },
      },
    ],
    global: { hold: null },
  });

  try {
    const guard = createLiveAfLegacyGuard(
      customDb,
      async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
      "/",
      async (session) => session.id === "hosted-worker",
    );
    const session = (id: string, run: string) =>
      ({
        id,
        af_run: run,
        status: "running",
      }) as Parameters<typeof guard.canAutoDeliverQueue>[0];

    expect(await guard.canAutoDeliverQueue(session("control", "run-control-only"))).toBe(false);
    expect(await guard.canAutoDeliverQueue(session("verify", "run-control-pid"))).toBe(false);
    expect(await guard.canAutoDeliverQueue(session("hosted-worker", "run-with-worker"))).toBe(true);
    expect(await guard.canAutoDeliverQueue(session("stale-worker", "run-with-worker"))).toBe(false);
  } finally {
    customDb.close();
  }
});
