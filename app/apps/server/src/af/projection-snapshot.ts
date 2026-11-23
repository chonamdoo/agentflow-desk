import type { AfBoardAllSnapshot, AfBoardProjectEntry, ProjectionDb } from "./projection-db";

export function projectionSnapshot(
  projectionDb: ProjectionDb | null,
  log: (message: string) => void,
): AfBoardAllSnapshot | null {
  if (!projectionDb?.isInitialized()) return null;
  const dump = projectionDb.dumpSnapshot();
  const globalMetaRaw = projectionDb.getMeta("global_json");
  let global: AfBoardAllSnapshot["global"];
  if (globalMetaRaw) {
    try {
      global = JSON.parse(globalMetaRaw);
    } catch (err) {
      log(`Failed to parse global_json: ${err instanceof Error ? err.message : String(err)}`);
    }
  }
  const selfRaw = projectionDb.getMeta("self_json");
  let self: AfBoardAllSnapshot["self"];
  if (selfRaw) {
    try {
      self = JSON.parse(selfRaw);
    } catch (err) {
      log(`Failed to parse self_json: ${err instanceof Error ? err.message : String(err)}`);
    }
  }
  const projects: AfBoardProjectEntry[] = dump.projects.map((p) => {
    const boardMeta = projectionDb.getBoardMeta(p.id);
    const runs = dump.runs.filter((r) => r.project === p.id).map((r) => r.row);
    const cards = dump.cards.filter((c) => c.project === p.id);
    return {
      id: p.id,
      path: p.path,
      kit: p.kit,
      board: {
        runs,
        cards,
        requests: boardMeta?.requests ?? [],
        prs: boardMeta?.prs ?? [],
        scope: boardMeta?.scope ?? undefined,
        control: boardMeta?.control ?? undefined,
        project: boardMeta?.project ?? undefined,
        roles: boardMeta?.roles ?? [],
        capacity: boardMeta?.capacity ?? undefined,
      },
    };
  });
  return {
    schema: "af-board/1",
    projects,
    global,
    self,
    state_root: projectionDb.getMeta("state_root") ?? undefined,
  };
}
