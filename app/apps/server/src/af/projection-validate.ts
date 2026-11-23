import { isAbsolute } from "node:path";
import type {
  AfBoardAllSnapshot,
  AfBoardProjectBoard,
  AfBoardProjectEntry,
  AfBoardPrRow,
} from "./projection-types";

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isNullableString(value: unknown): boolean {
  return value === undefined || value === null || typeof value === "string";
}

function isOptionalStringArray(value: unknown): boolean {
  return (
    value === undefined ||
    value === null ||
    (Array.isArray(value) && value.every((x) => typeof x === "string"))
  );
}

export function isValidWorktreePath(value: unknown): value is string {
  return (
    typeof value === "string" && value.length > 0 && isAbsolute(value) && !value.includes("\0")
  );
}

export function runRequiresWorktree(run: { readonly card_state: string }): boolean {
  return run.card_state === "WORKING";
}

export function hasCompleteWorktreeProjection(snapshot: AfBoardAllSnapshot): boolean {
  if (!Array.isArray(snapshot.projects)) return false;
  for (const entry of snapshot.projects) {
    if (!isRecord(entry) || !isRecord(entry.board) || !Array.isArray(entry.board.runs)) {
      return false;
    }
    for (const run of entry.board.runs) {
      if (!isRecord(run) || typeof run.card_state !== "string") return false;
      if (run.worktree != null) {
        if (!isValidWorktreePath(run.worktree)) return false;
      } else if (runRequiresWorktree(run as { card_state: string })) {
        return false;
      }
    }
  }
  return true;
}

export function validatePrRows(prs: unknown, projectId: string): asserts prs is AfBoardPrRow[] {
  if (!Array.isArray(prs)) {
    throw new Error(`Invalid snapshot board.prs for ${projectId}`);
  }
  for (const [index, pr] of prs.entries()) {
    if (
      !isRecord(pr) ||
      typeof pr.run !== "string" ||
      !/^[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(pr.run) ||
      typeof pr.sha !== "string" ||
      !pr.sha.trim() ||
      typeof pr.url !== "string" ||
      !pr.url.trim() ||
      typeof pr.merged !== "boolean"
    ) {
      throw new Error(`Invalid snapshot PR row at index ${index} for ${projectId}`);
    }
  }
}

function validateRunActions(actions: unknown, projectId: string, runIndex: number): void {
  if (actions === undefined || actions === null) return;
  if (!Array.isArray(actions)) {
    throw new Error(`Invalid snapshot run actions at index ${runIndex} for ${projectId}`);
  }
  for (let k = 0; k < actions.length; k += 1) {
    const action = actions[k];
    if (!isRecord(action) || typeof action.op !== "string") {
      throw new Error(`Invalid snapshot run action at ${runIndex}.${k} for ${projectId}`);
    }
    if (action.argv !== undefined) {
      if (!Array.isArray(action.argv) || action.argv.some((arg) => typeof arg !== "string")) {
        throw new Error(`Invalid snapshot run action argv at ${runIndex}.${k} for ${projectId}`);
      }
    }
    if (action.choices !== undefined) {
      if (!Array.isArray(action.choices)) {
        throw new Error(`Invalid snapshot run action choices at ${runIndex}.${k} for ${projectId}`);
      }
      for (const choice of action.choices) {
        if (
          !isRecord(choice) ||
          typeof choice.label !== "string" ||
          !Array.isArray(choice.argv) ||
          choice.argv.some((arg) => typeof arg !== "string")
        ) {
          throw new Error(`Invalid snapshot run choice at ${runIndex}.${k} for ${projectId}`);
        }
      }
    }
  }
}

export function validateProjectEntry(entry: unknown, index: number): AfBoardProjectEntry {
  if (!isRecord(entry)) {
    throw new Error(`Invalid snapshot project at index ${index}`);
  }
  if (typeof entry.id !== "string" || entry.id.length === 0) {
    throw new Error(`Invalid snapshot project id at index ${index}`);
  }
  if (typeof entry.path !== "string") {
    throw new Error(`Invalid snapshot project path for ${entry.id}`);
  }
  if (!isRecord(entry.board)) {
    throw new Error(`Invalid snapshot board object for ${entry.id}`);
  }
  if (!Array.isArray(entry.board.runs)) {
    throw new Error(`Invalid snapshot board.runs for ${entry.id}`);
  }
  const seenRunIds = new Set<string>();
  for (let j = 0; j < entry.board.runs.length; j += 1) {
    const runItem = entry.board.runs[j];
    if (
      !isRecord(runItem) ||
      typeof runItem.run !== "string" ||
      runItem.run.length === 0 ||
      typeof runItem.desired !== "string" ||
      typeof runItem.card_state !== "string" ||
      !isNullableString(runItem.origin) ||
      !isOptionalStringArray(runItem.exec_args)
    ) {
      throw new Error(`Invalid snapshot run row at index ${j} for ${entry.id}`);
    }
    if (seenRunIds.has(runItem.run)) {
      throw new Error(`Duplicate run id ${runItem.run} at index ${j} for ${entry.id}`);
    }
    if (runItem.worktree != null) {
      if (!isValidWorktreePath(runItem.worktree)) {
        throw new Error(`Invalid worktree for run ${runItem.run} in ${entry.id}`);
      }
    } else if (runRequiresWorktree(runItem as { card_state: string })) {
      throw new Error(`Missing worktree for WORKING run ${runItem.run} in ${entry.id}`);
    }
    seenRunIds.add(runItem.run);
    validateRunActions(runItem.actions, entry.id, j);
  }
  if (!Array.isArray(entry.board.cards)) {
    throw new Error(`Invalid snapshot board.cards for ${entry.id}`);
  }
  if (entry.board.prs !== undefined) validatePrRows(entry.board.prs, entry.id);
  const seenCardKeys = new Set<string>();
  for (let j = 0; j < entry.board.cards.length; j += 1) {
    const cardItem = entry.board.cards[j];
    if (
      !isRecord(cardItem) ||
      typeof cardItem.key !== "string" ||
      cardItem.key.length === 0 ||
      typeof cardItem.card_state !== "string" ||
      !isNullableString(cardItem.origin) ||
      !isNullableString(cardItem.title) ||
      !isNullableString(cardItem.provider) ||
      !isNullableString(cardItem.host) ||
      !isNullableString(cardItem.request_id) ||
      !isNullableString(cardItem.run) ||
      !isOptionalStringArray(cardItem.exec_args)
    ) {
      throw new Error(`Invalid snapshot card row at index ${j} for ${entry.id}`);
    }
    if (seenCardKeys.has(cardItem.key)) {
      throw new Error(`Duplicate card key ${cardItem.key} at index ${j} for ${entry.id}`);
    }
    seenCardKeys.add(cardItem.key);
  }
  return entry as unknown as AfBoardProjectEntry;
}

function parseBoardObject(raw: string): Record<string, unknown> {
  const parsed: unknown = JSON.parse(raw.trim());
  if (!isRecord(parsed)) {
    throw new Error("Board snapshot must be a JSON object");
  }
  if (parsed.schema !== "af-board/1") {
    throw new Error(`Unsupported board snapshot schema: ${String(parsed.schema)}`);
  }
  return parsed;
}

export function parseBoardSnapshot(raw: string): AfBoardAllSnapshot {
  const parsed = parseBoardObject(raw);
  if (!Array.isArray(parsed.projects)) {
    throw new Error("Board snapshot projects must be an array");
  }
  return parsed as unknown as AfBoardAllSnapshot;
}

export function parseSingleOrAllBoardSnapshot(
  raw: string,
  fallbackProject: { readonly id: string; readonly path: string },
): AfBoardAllSnapshot {
  const parsed = parseBoardObject(raw);
  if (Array.isArray(parsed.projects)) {
    return parsed as unknown as AfBoardAllSnapshot;
  }
  if (!Array.isArray(parsed.runs) || !Array.isArray(parsed.cards)) {
    throw new Error("Board snapshot runs and cards must be arrays");
  }
  const projectMeta = isRecord(parsed.project) ? parsed.project : undefined;
  const projectId =
    typeof projectMeta?.id === "string" && projectMeta.id.length > 0
      ? projectMeta.id
      : fallbackProject.id;
  const projectPath =
    typeof projectMeta?.path === "string" && projectMeta.path.length > 0
      ? projectMeta.path
      : fallbackProject.path;
  return {
    schema: "af-board/1",
    projects: [
      {
        id: projectId,
        path: projectPath,
        board: parsed as unknown as AfBoardProjectBoard,
      },
    ],
  };
}
