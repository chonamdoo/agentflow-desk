import { join } from "node:path";
import type { AfBoardAllSnapshot } from "../../src/af/projection-db";

export function afAssemblyBoard(projectDir: string): AfBoardAllSnapshot {
  return {
    schema: "af-board/1",
    state_root: "/var/af/state",
    projects: [
      {
        id: "p1",
        path: projectDir,
        kit: {
          version: "0.1.0",
          digest: "sha256-test",
          capabilities: ["run"],
          differs_from_machine: true,
        },
        board: {
          cards: [
            {
              key: "card-1",
              origin: "card:card-1",
              title: "Test Card 1",
              provider: "claude",
              host: "host-1",
              request_id: "req-1",
              run: "run-1",
              card_state: "NEEDS_YOU",
            },
            {
              key: "run:run-orphan",
              origin: null,
              title: "Terminal Run",
              provider: "codex",
              host: "host-1",
              request_id: null,
              run: "run-orphan",
              card_state: "WORKING",
            },
          ],
          runs: [
            {
              run: "run-1",
              desired: "live",
              intent_pending: false,
              origin: "card:card-1",
              request_id: "req-1",
              attempt: { task: "t1", n: 1 },
              waiting_on: "human_approval",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: true, pid: 1234, verb: "test" },
              card_state: "NEEDS_YOU",
              actions: [
                {
                  op: "approve",
                  label: "승인",
                  argv: ["approve", "--run", "run-1"],
                },
              ],
            },
            {
              run: "run-orphan",
              worktree: join(projectDir, "wt", "run-orphan"),
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              scope: {
                frozen: false,
                leaves: [{ leaf: "leaf-1", members: 1, supervisor_alive: true }],
              },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
            },
          ],
          scope: { grade: "A", containment: "landlock", root: projectDir },
          control: { hold: null },
        },
      },
    ],
    global: {
      hold: { gen: 1, mode: "pause", scope: "global" },
    },
  };
}
