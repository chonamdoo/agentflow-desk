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

function recomputeCounts(
  rows: readonly WorkBoardRow[],
  bots: readonly BotTreeSummary[],
): {
  readonly workingCount: number;
  readonly needsYouCount: number;
  readonly bots: readonly BotTreeSummary[];
} {
  const botWorking = new Map<string, number>();
  const botNeedsYou = new Map<string, number>();
  let workingCount = 0;
  let needsYouCount = 0;
  for (const row of rows) {
    if (row.bucket === "in_progress") {
      workingCount += 1;
      if (row.botId) {
        botWorking.set(row.botId, (botWorking.get(row.botId) ?? 0) + 1);
      }
    } else if (row.bucket === "needs_you") {
      needsYouCount += 1;
      if (row.botId) {
        botNeedsYou.set(row.botId, (botNeedsYou.get(row.botId) ?? 0) + 1);
      }
    }
  }
  return {
    workingCount,
    needsYouCount,
    bots: bots.map((b) => {
      const wc = botWorking.get(b.botId) ?? 0;
      const ny = botNeedsYou.get(b.botId) ?? 0;
      return {
        ...b,
        workingCount: wc,
        needsYouCount: ny,
        activeRing: wc > 0,
      };
    }),
  };
}

export function applyWorkBoardSnapshot(
  current: WorkBoardProjectionState,
  snapshot: WorkBoardSnapshot,
): WorkBoardProjectionState {
  if (snapshot.epoch < current.epoch) {
    return current;
  }
  if (snapshot.epoch === current.epoch && snapshot.seq < current.seq) {
    return current;
  }
  const sortedRows = [...snapshot.rows].sort(compareRowsDesc);
  return {
    epoch: snapshot.epoch,
    seq: snapshot.seq,
    asOf: snapshot.asOf,
    workingCount: snapshot.workingCount,
    needsYouCount: snapshot.needsYouCount,
    bots: snapshot.bots,
    rows: sortedRows,
    nextCursor: snapshot.nextCursor,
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
  const removeSet = new Set(msg.removedRowIds);
  const byId = new Map<string, WorkBoardRow>();
  for (const existing of current.rows) {
    if (!removeSet.has(existing.rowId)) {
      byId.set(existing.rowId, existing);
    }
  }
  for (const row of msg.upsertedRows) {
    if (!removeSet.has(row.rowId)) {
      byId.set(row.rowId, row);
    }
  }
  const nextRows = Array.from(byId.values()).sort(compareRowsDesc);
  const baseBots = msg.bots ?? current.bots;
  const derived = recomputeCounts(nextRows, baseBots);
  return {
    epoch: msg.epoch,
    seq: msg.seq,
    asOf: msg.asOf,
    workingCount: derived.workingCount,
    needsYouCount: derived.needsYouCount,
    bots: derived.bots,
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
