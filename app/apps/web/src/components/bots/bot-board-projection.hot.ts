import type {
  BotTreeSummary,
  WorkBoardBucket,
  WorkBoardRow,
  WorkBoardSnapshot,
  WorkBoardStreamMessage,
} from "@codeden/contracts";

export interface WorkBoardProjectionState {
  readonly epoch: number;
  readonly seq: number;
  readonly asOf: number;
  readonly workingCount: number;
  readonly needsYouCount: number;
  readonly bots: readonly BotTreeSummary[];
  readonly rows: readonly WorkBoardRow[];
  readonly nextCursor: string | null;
}

export function createEmptyWorkBoardProjection(nowMs = 0): WorkBoardProjectionState {
  return {
    epoch: 0,
    seq: -1,
    asOf: nowMs,
    workingCount: 0,
    needsYouCount: 0,
    bots: [],
    rows: [],
    nextCursor: null,
  };
}

function compareRowsDesc(a: WorkBoardRow, b: WorkBoardRow): number {
  if (b.updatedAt !== a.updatedAt) return b.updatedAt - a.updatedAt;
  return a.rowId < b.rowId ? 1 : a.rowId > b.rowId ? -1 : 0;
}

function isActiveWorkingRow(row: WorkBoardRow): boolean {
  if (row.truth === "bot") {
    const st = row.botRunState.toUpperCase();
    return (
      st === "PRECHECK" || st === "RUNNING" || st === "VERIFYING" || st === "WAITING_DELEGATION"
    );
  }
  const st = row.cardState.toUpperCase();
  return st === "WORKING" || st === "RUNNING" || st === "ABORTING";
}

const rowIndexMaps = new WeakMap<readonly WorkBoardRow[], Map<string, number>>();
const botIndexMaps = new WeakMap<readonly BotTreeSummary[], Map<string, number>>();

function getRowIndexMap(rows: readonly WorkBoardRow[]): Map<string, number> {
  let map = rowIndexMaps.get(rows);
  if (!map) {
    map = new Map<string, number>();
    for (let i = 0; i < rows.length; i += 1) {
      const row = rows[i];
      if (row) map.set(row.rowId, i);
    }
    rowIndexMaps.set(rows, map);
  }
  return map;
}

function getBotIndexMap(bots: readonly BotTreeSummary[]): Map<string, number> {
  let map = botIndexMaps.get(bots);
  if (!map) {
    map = new Map<string, number>();
    for (let i = 0; i < bots.length; i += 1) {
      const bot = bots[i];
      if (bot) map.set(bot.botId, i);
    }
    botIndexMaps.set(bots, map);
  }
  return map;
}

function updateRowIndicesFrom(
  rows: readonly WorkBoardRow[],
  map: Map<string, number>,
  startIdx: number,
): void {
  for (let i = startIdx; i < rows.length; i += 1) {
    const row = rows[i];
    if (row) map.set(row.rowId, i);
  }
}

function findInsertIndexDesc(rows: readonly WorkBoardRow[], target: WorkBoardRow): number {
  let lo = 0;
  let hi = rows.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    const midRow = rows[mid];
    if (midRow && compareRowsDesc(midRow, target) <= 0) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

function adjustBotCounts(
  bots: BotTreeSummary[],
  botMap: Map<string, number>,
  botId: string | null,
  workingDelta: number,
  needsYouDelta: number,
): void {
  if (!botId || (workingDelta === 0 && needsYouDelta === 0)) return;
  const idx = botMap.get(botId);
  if (idx === undefined) return;
  const bot = bots[idx];
  if (!bot) return;
  const nextWorking = Math.max(0, bot.workingCount + workingDelta);
  const nextNeeds = Math.max(0, bot.needsYouCount + needsYouDelta);
  bots[idx] = {
    ...bot,
    workingCount: nextWorking,
    needsYouCount: nextNeeds,
    activeRing: nextWorking > 0,
  };
}

function sortRowsDesc(rows: readonly WorkBoardRow[]): WorkBoardRow[] {
  const len = rows.length;
  if (len <= 1) return rows.length === 0 ? [] : [rows[0] as WorkBoardRow];
  const sorted: WorkBoardRow[] = [];
  for (let i = 0; i < len; i += 1) {
    const row = rows[i];
    if (!row) continue;
    const idx = findInsertIndexDesc(sorted, row);
    sorted.splice(idx, 0, row);
  }
  return sorted;
}

export interface ApplyWorkBoardSnapshotOptions {
  readonly merge?: boolean;
}

export function applyWorkBoardSnapshot(
  current: WorkBoardProjectionState,
  snapshot: WorkBoardSnapshot,
  options?: ApplyWorkBoardSnapshotOptions,
): WorkBoardProjectionState {
  if (!snapshot || !Array.isArray(snapshot.rows)) {
    return current;
  }
  if (snapshot.epoch < current.epoch) {
    return current;
  }
  if (snapshot.epoch === current.epoch && snapshot.seq < current.seq) {
    return current;
  }
  const mergeRows = options?.merge === true && snapshot.epoch === current.epoch;
  const deduped = new Map<string, WorkBoardRow>();
  if (mergeRows) {
    for (let i = 0; i < current.rows.length; i += 1) {
      const row = current.rows[i];
      if (row) deduped.set(row.rowId, row);
    }
  }
  for (let i = 0; i < snapshot.rows.length; i += 1) {
    const row = snapshot.rows[i];
    if (row) deduped.set(row.rowId, row);
  }
  const sortedRows = sortRowsDesc(Array.from(deduped.values()));
  const bots = Array.isArray(snapshot.bots) ? snapshot.bots.slice() : current.bots.slice();
  getRowIndexMap(sortedRows);
  getBotIndexMap(bots);
  return {
    epoch: snapshot.epoch,
    seq: snapshot.seq,
    asOf: snapshot.asOf ?? current.asOf,
    workingCount: snapshot.workingCount ?? 0,
    needsYouCount: snapshot.needsYouCount ?? 0,
    bots,
    rows: sortedRows,
    nextCursor: snapshot.nextCursor ?? null,
  };
}

export function applyWorkBoardStreamMessage(
  current: WorkBoardProjectionState,
  msg: WorkBoardStreamMessage,
): WorkBoardProjectionState {
  if (msg.kind === "snapshot") {
    return applyWorkBoardSnapshot(current, msg);
  }
  if (msg.epoch < current.epoch) {
    return current;
  }
  if (msg.epoch === current.epoch && msg.seq <= current.seq) {
    return current;
  }
  if (msg.removedRowIds.length === 0 && msg.upsertedRows.length === 0) {
    const nextBots = msg.bots ? msg.bots.slice() : undefined;
    if (nextBots) getBotIndexMap(nextBots);
    return {
      ...current,
      epoch: msg.epoch,
      seq: msg.seq,
      asOf: msg.asOf,
      ...(nextBots ? { bots: nextBots } : {}),
    };
  }

  const nextRows = current.rows.slice();
  const nextBots = (msg.bots ?? current.bots).slice();
  const rowMap = getRowIndexMap(nextRows);
  const botMap = getBotIndexMap(nextBots);
  let workingCount = current.workingCount;
  let needsYouCount = current.needsYouCount;
  const applyBotCountDeltas = !msg.bots;

  for (let i = 0; i < msg.removedRowIds.length; i += 1) {
    const removedId = msg.removedRowIds[i];
    if (!removedId) continue;
    const idx = rowMap.get(removedId);
    if (idx === undefined) continue;
    const oldRow = nextRows[idx];
    nextRows.splice(idx, 1);
    rowMap.delete(removedId);
    updateRowIndicesFrom(nextRows, rowMap, idx);
    if (oldRow) {
      const wd = isActiveWorkingRow(oldRow) ? -1 : 0;
      const nd = oldRow.bucket === "needs_you" ? -1 : 0;
      workingCount = Math.max(0, workingCount + wd);
      needsYouCount = Math.max(0, needsYouCount + nd);
      if (applyBotCountDeltas) {
        adjustBotCounts(nextBots, botMap, oldRow.botId, wd, nd);
      }
    }
  }

  for (let i = 0; i < msg.upsertedRows.length; i += 1) {
    const row = msg.upsertedRows[i];
    if (!row) continue;
    let isRemoved = false;
    for (let r = 0; r < msg.removedRowIds.length; r += 1) {
      if (msg.removedRowIds[r] === row.rowId) {
        isRemoved = true;
        break;
      }
    }
    if (isRemoved) continue;

    const existingIdx = rowMap.get(row.rowId);
    const prevRow = existingIdx !== undefined ? nextRows[existingIdx] : undefined;
    const prevWasWorking = prevRow ? isActiveWorkingRow(prevRow) : false;
    const prevWasNeeds = prevRow ? prevRow.bucket === "needs_you" : false;
    const nextIsWorking = isActiveWorkingRow(row);
    const nextIsNeeds = row.bucket === "needs_you";
    const totalWd = (nextIsWorking ? 1 : 0) - (prevWasWorking ? 1 : 0);
    const totalNd = (nextIsNeeds ? 1 : 0) - (prevWasNeeds ? 1 : 0);
    workingCount = Math.max(0, workingCount + totalWd);
    needsYouCount = Math.max(0, needsYouCount + totalNd);

    if (existingIdx !== undefined && prevRow && compareRowsDesc(prevRow, row) === 0) {
      nextRows[existingIdx] = row;
    } else {
      let dirtyStart = nextRows.length;
      if (existingIdx !== undefined) {
        nextRows.splice(existingIdx, 1);
        dirtyStart = existingIdx;
      }
      const insertIdx = findInsertIndexDesc(nextRows, row);
      nextRows.splice(insertIdx, 0, row);
      dirtyStart = Math.min(dirtyStart, insertIdx);
      updateRowIndicesFrom(nextRows, rowMap, dirtyStart);
    }

    if (applyBotCountDeltas) {
      if (prevRow && prevRow.botId !== row.botId) {
        adjustBotCounts(
          nextBots,
          botMap,
          prevRow.botId,
          prevWasWorking ? -1 : 0,
          prevWasNeeds ? -1 : 0,
        );
        adjustBotCounts(nextBots, botMap, row.botId, nextIsWorking ? 1 : 0, nextIsNeeds ? 1 : 0);
      } else {
        adjustBotCounts(nextBots, botMap, row.botId, totalWd, totalNd);
      }
    }
  }

  return {
    epoch: msg.epoch,
    seq: msg.seq,
    asOf: msg.asOf,
    workingCount,
    needsYouCount,
    bots: nextBots,
    rows: nextRows,
    nextCursor: current.nextCursor,
  };
}

export function projectWorkBoardBuckets(
  rows: readonly WorkBoardRow[],
): Record<WorkBoardBucket, WorkBoardRow[]> {
  const out: Record<WorkBoardBucket, WorkBoardRow[]> = {
    needs_you: [],
    in_progress: [],
    planned: [],
    closed: [],
    automations: [],
  };
  for (const row of rows) {
    out[row.bucket].push(row);
  }
  return out;
}

export function formatRelativeAgeFromAsOf(updatedAt: number, asOf: number): string {
  const diffSec = Math.max(0, Math.floor((asOf - updatedAt) / 1000));
  if (diffSec < 60) return "방금 전";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}분 전`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour}시간 전`;
  const diffDay = Math.floor(diffHour / 24);
  return `${diffDay}일 전`;
}
