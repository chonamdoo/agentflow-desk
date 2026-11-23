import type { DatabaseSync } from "node:sqlite";
import {
  DISPLAY_PROJECT_LINK_PREFIX,
  GITHUB_DISPLAY_PREFIX,
  mapCardRow,
  PROJECT_BOARD_PREFIX,
  type RawCardRow,
  readCardsFromDb,
  readProjectsFromDb,
  readRunsFromDb,
} from "./projection-sqlite";
import type {
  AfBoardProjectEntry,
  AfBoardRunRow,
  ProjectionCardRecord,
  ProjectionProjectBoardMeta,
  ProjectionRunRecord,
  ProjectionSnapshotDump,
} from "./projection-types";
import { validatePrRows } from "./projection-validate";

export function readRunFromDb(
  client: DatabaseSync,
  projectId: string,
  runId: string,
): ProjectionRunRecord | null {
  const row = client
    .prepare(
      "SELECT project, run, origin, card_state, desired, row_json FROM runs WHERE project = ? AND run = ?",
    )
    .get(projectId, runId) as
    | {
        project: string;
        run: string;
        origin: string | null;
        card_state: string;
        desired: string;
        row_json: string;
      }
    | undefined;
  if (!row) return null;
  return {
    project: row.project,
    run: row.run,
    origin: row.origin,
    card_state: row.card_state,
    desired: row.desired,
    row: JSON.parse(row.row_json) as AfBoardRunRow,
  };
}

export function readCardFromDb(
  client: DatabaseSync,
  projectId: string,
  key: string,
): ProjectionCardRecord | null {
  const row = client
    .prepare(
      "SELECT project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json FROM cards WHERE project = ? AND key = ?",
    )
    .get(projectId, key) as RawCardRow | undefined;
  return row ? mapCardRow(row) : null;
}

export function readBoardMetaFromDb(
  client: DatabaseSync,
  projectId: string,
): ProjectionProjectBoardMeta | null {
  const row = client
    .prepare("SELECT v FROM meta WHERE k = ?")
    .get(`${PROJECT_BOARD_PREFIX}${projectId}`) as { v: string } | undefined;
  if (!row) return null;
  const { snapshot_verified: _snapshotVerified, ...meta } = JSON.parse(
    row.v,
  ) as ProjectionProjectBoardMeta & { snapshot_verified?: true };
  validatePrRows(meta.prs, projectId);
  return meta;
}

export function readDumpFromDb(client: DatabaseSync): ProjectionSnapshotDump {
  client.exec("BEGIN;");
  try {
    const projects = readProjectsFromDb(client);
    const runs = readRunsFromDb(client);
    const cards = readCardsFromDb(client);
    const metaRows = client
      .prepare("SELECT k, v FROM meta WHERE k NOT GLOB ? ORDER BY k ASC")
      .all(`${DISPLAY_PROJECT_LINK_PREFIX}*`) as Array<{ k: string; v: string }>;
    const meta: Record<string, string> = {};
    for (const row of metaRows) {
      meta[row.k] = row.v;
    }
    client.exec("COMMIT;");
    return { projects, runs, cards, meta };
  } catch (err) {
    try {
      if (client.isOpen) {
        client.exec("ROLLBACK;");
      }
    } catch {
      throw err;
    }
    throw err;
  }
}

export function pruneProjectsFromDb(
  client: DatabaseSync,
  activeIds: ReadonlySet<string>,
  onPruned?: (id: string) => void,
): void {
  const existingProjects = client.prepare("SELECT id FROM projects").all() as Array<{ id: string }>;
  for (const { id } of existingProjects) {
    if (activeIds.has(id)) continue;
    client.prepare("DELETE FROM runs WHERE project = ?").run(id);
    client.prepare("DELETE FROM cards WHERE project = ?").run(id);
    client.prepare("DELETE FROM projects WHERE id = ?").run(id);
    client.prepare("DELETE FROM meta WHERE k = ?").run(`${PROJECT_BOARD_PREFIX}${id}`);
    client.prepare("DELETE FROM meta WHERE k = ?").run(`${GITHUB_DISPLAY_PREFIX}${id}`);
    onPruned?.(id);
  }
}

export function writeProjectToDb(
  client: DatabaseSync,
  entry: AfBoardProjectEntry,
  snapshotVerified = false,
): void {
  client
    .prepare("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, ?)")
    .run(entry.id, entry.path, JSON.stringify(entry.kit ?? entry.board.kit ?? null));

  client.prepare("DELETE FROM runs WHERE project = ?").run(entry.id);
  const insertRun = client.prepare(
    "INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES (?, ?, ?, ?, ?, ?)",
  );
  for (const runRow of entry.board.runs) {
    insertRun.run(
      entry.id,
      runRow.run,
      runRow.origin ?? null,
      runRow.card_state,
      runRow.desired,
      JSON.stringify(runRow),
    );
  }

  client.prepare("DELETE FROM cards WHERE project = ?").run(entry.id);
  const insertCard = client.prepare(
    "INSERT INTO cards (project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
  );
  for (const cardRow of entry.board.cards) {
    insertCard.run(
      entry.id,
      cardRow.key,
      cardRow.origin ?? null,
      cardRow.title ?? null,
      cardRow.provider ?? null,
      cardRow.host ?? null,
      cardRow.request_id ?? null,
      cardRow.run ?? null,
      cardRow.card_state,
      Array.isArray(cardRow.exec_args) && cardRow.exec_args.length > 0
        ? JSON.stringify(cardRow.exec_args)
        : null,
    );
  }

  const boardMeta: ProjectionProjectBoardMeta = {
    control: entry.board.control ?? null,
    scope: entry.board.scope ?? null,
    requests: entry.board.requests ?? [],
    prs: entry.board.prs ?? [],
    roles: entry.board.roles ?? [],
    capacity: entry.board.capacity ?? null,
    project: entry.board.project ?? null,
  };
  client
    .prepare("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)")
    .run(
      `${PROJECT_BOARD_PREFIX}${entry.id}`,
      JSON.stringify({ ...boardMeta, snapshot_verified: snapshotVerified || undefined }),
    );
}
