import { utimesSync, writeFileSync } from "node:fs";
import type { AfScope } from "@codeden/contracts";
import type { AfBoardAllSnapshot } from "../../src/af/projection-db";

type ProjectBoard = AfBoardAllSnapshot["projects"][number]["board"];

export function attachSnapshot(
  project: { id: string; path: string },
  cards: ProjectBoard["cards"],
  runs: ProjectBoard["runs"],
): AfBoardAllSnapshot {
  return {
    schema: "af-board/1",
    projects: [
      { id: project.id, path: project.path, board: { schema: "af-board/1", cards, runs } },
    ],
  };
}

export function admitWorker(scope: AfScope, now?: number): void {
  writeFileSync(
    scope.statusFile,
    JSON.stringify({ scope: "admitted", run: scope.run, leaf: "worker-1", pid: 123 }),
  );
  if (now !== undefined) utimesSync(scope.statusFile, now / 1_000, now / 1_000);
}
