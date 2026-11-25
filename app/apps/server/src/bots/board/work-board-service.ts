import { existsSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  type AfWorkRow,
  type BotTreeSummary,
  type BotWorkRow,
  type StopReason,
  type WorkBoardBucket,
  type WorkBoardRow,
  type WorkBoardSnapshot,
  WorkBoardSnapshotSchema,
} from "@codeden/contracts";
import { SCOPE_TIER_BY_PROVIDER, scopeTierForProvider } from "@codeden/providers";

export interface WorkBoardProjectionPort {
  isInitialized(): boolean;
  dumpSnapshot(): {
    readonly projects: ReadonlyArray<{ readonly id: string }>;
    readonly cards: ReadonlyArray<{
      readonly project: string;
      readonly key: string;
      readonly card_state: string;
      readonly title: string | null;
      readonly run: string | null;
    }>;
    readonly runs: ReadonlyArray<{
      readonly project: string;
      readonly run: string;
      readonly card_state: string;
      readonly desired: string;
      readonly row: unknown;
    }>;
  };
  getBoardMeta(
    projectId: string,
  ):
    | { readonly control?: { readonly hold?: { readonly mode: "pause" | "cancel" } | null } | null }
    | null
    | undefined;
  getMeta(key: string): string | null;
}

function classifyAfCardBucket(cardState: string): WorkBoardBucket {
  const upper = cardState.trim().toUpperCase();
  if (
    upper === "NEEDS_YOU" ||
    upper === "BLOCKED" ||
    upper === "READY_TO_MERGE" ||
    upper === "PR_OPEN"
  ) {
    return "needs_you";
  }
  if (upper === "WORKING" || upper === "ABORTING" || upper === "RUNNING") {
    return "in_progress";
  }
  if (
    upper === "UNPROJECTED" ||
    upper === "QUEUED" ||
    upper === "SUBMITTED" ||
    upper === "IDLE" ||
    upper === "PAUSED" ||
    upper === "PENDING"
  ) {
    return "planned";
  }
  return "closed";
}

function isActiveWorkingRow(row: WorkBoardRow): boolean {
  if (row.truth === "bot") {
    const upper = row.botRunState.trim().toUpperCase();
    return (
      upper === "PRECHECK" ||
      upper === "RUNNING" ||
      upper === "VERIFYING" ||
      upper === "WAITING_DELEGATION"
    );
  }
  const upper = row.cardState.trim().toUpperCase();
  return upper === "WORKING" || upper === "RUNNING" || upper === "ABORTING";
}

function classifyBotRunBucket(botRunState: string): WorkBoardBucket {
  const upper = botRunState.trim().toUpperCase();
  if (
    upper === "NEEDS_YOU" ||
    upper === "WAITING_APPROVAL" ||
    upper === "WAITING_HUMAN_WALL" ||
    upper === "AWAITING_SIGNOFF"
  ) {
    return "needs_you";
  }
  if (
    upper === "PRECHECK" ||
    upper === "RUNNING" ||
    upper === "VERIFYING" ||
    upper === "WAITING_DELEGATION"
  ) {
    return "in_progress";
  }
  if (upper === "QUEUED") {
    return "planned";
  }
  return "closed";
}

export function isNonExternalAgentProvider(providerId: string): boolean {
  return scopeTierForProvider(providerId) !== "external";
}

export function listDeclaredNonExternalProviders(): Array<{
  readonly harness: string;
  readonly tier: "scoped" | "unscoped";
}> {
  const out: Array<{ readonly harness: string; readonly tier: "scoped" | "unscoped" }> = [];
  for (const [harness, tier] of Object.entries(SCOPE_TIER_BY_PROVIDER)) {
    if (tier === "scoped" || tier === "unscoped") {
      out.push({ harness, tier });
    }
  }
  return out;
}

function hasTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

function normalizeEpochMs(value: unknown): number | null {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) return null;
  if (value === 0) return 0;
  return value < 1e11 ? Math.round(value * 1000) : Math.round(value);
}

function readBoardRevision(
  db: DatabaseSync,
  globalEstop: { readonly active: boolean; readonly epoch: number },
): { readonly epoch: number; readonly seq: number } {
  let epoch = Math.max(1, globalEstop.epoch);
  let seq = 0;
  if (hasTable(db, "desk_flags")) {
    const epochRow = db
      .prepare("SELECT value FROM desk_flags WHERE key = 'workboard_epoch'")
      .get() as { readonly value?: string } | undefined;
    const parsedEpoch = epochRow?.value ? Number.parseInt(epochRow.value, 10) : 0;
    if (Number.isInteger(parsedEpoch) && parsedEpoch > epoch) {
      epoch = parsedEpoch;
    }
    const seqRow = db.prepare("SELECT value FROM desk_flags WHERE key = 'workboard_seq'").get() as
      | { readonly value?: string }
      | undefined;
    const parsedSeq = seqRow?.value ? Number.parseInt(seqRow.value, 10) : 0;
    if (Number.isInteger(parsedSeq) && parsedSeq > seq) {
      seq = parsedSeq;
    }
  }
  if (hasTable(db, "events")) {
    try {
      const row = db.prepare("SELECT COALESCE(MAX(seq), 0) AS maxSeq FROM events").get() as
        | { readonly maxSeq?: number }
        | undefined;
      if (typeof row?.maxSeq === "number" && Number.isFinite(row.maxSeq) && row.maxSeq > seq) {
        seq = Math.trunc(row.maxSeq);
      }
    } catch (err) {
      console.error("Failed to read events max seq", err);
    }
  }
  if (hasTable(db, "bot_run_events")) {
    try {
      const row = db.prepare("SELECT COALESCE(MAX(seq), 0) AS maxSeq FROM bot_run_events").get() as
        | { readonly maxSeq?: number }
        | undefined;
      if (typeof row?.maxSeq === "number" && Number.isFinite(row.maxSeq) && row.maxSeq > seq) {
        seq = Math.trunc(row.maxSeq);
      }
    } catch (err) {
      console.error("Failed to read bot_run_events max seq", err);
    }
  }
  return { epoch, seq };
}

function readEstopState(db: DatabaseSync): { readonly active: boolean; readonly epoch: number } {
  if (!hasTable(db, "desk_flags")) return { active: false, epoch: 0 };
  const estopRow = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
    | { readonly value?: string }
    | undefined;
  const epochRow = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'").get() as
    | { readonly value?: string }
    | undefined;
  const epoch = epochRow?.value ? Number.parseInt(epochRow.value, 10) : 0;
  return {
    active: estopRow?.value === "1",
    epoch: Number.isInteger(epoch) && epoch >= 0 ? epoch : 0,
  };
}

function deriveBotStopReason(input: {
  readonly globalEstop: { readonly active: boolean; readonly epoch: number };
  readonly botState: string;
  readonly runState: string;
  readonly lastReasonCode?: string | null;
  readonly tokensUsed?: number;
  readonly tokenBudget?: number;
  readonly retryAt?: number | null;
  readonly missingCapability?: string | null;
}): StopReason | null {
  if (input.globalEstop.active || input.botState === "estopped" || input.runState === "ESTOPPED") {
    return { kind: "estop", estopEpoch: input.globalEstop.epoch };
  }
  if (input.missingCapability) {
    return { kind: "capability_unavailable", capability: input.missingCapability };
  }
  if (
    input.lastReasonCode === "budget_halt" ||
    input.lastReasonCode === "token_budget_exceeded" ||
    (typeof input.tokensUsed === "number" &&
      typeof input.tokenBudget === "number" &&
      input.tokenBudget > 0 &&
      input.tokensUsed >= input.tokenBudget)
  ) {
    return { kind: "budget_halt", messageKo: "설정된 작업 토큰 예산 한도에 도달했습니다." };
  }
  if (input.lastReasonCode === "provider_backoff") {
    const retryAt = normalizeEpochMs(input.retryAt);
    return {
      kind: "provider_backoff",
      retryAt,
      autoResumeEligible: retryAt !== null,
    };
  }
  if (input.botState === "paused") {
    return { kind: "human_hold", mode: "paused" };
  }
  return null;
}

function compareRowsDesc(a: WorkBoardRow, b: WorkBoardRow): number {
  if (b.updatedAt !== a.updatedAt) return b.updatedAt - a.updatedAt;
  return a.rowId < b.rowId ? 1 : a.rowId > b.rowId ? -1 : 0;
}

function parseCursor(
  rawCursor: string | null | undefined,
): { readonly updatedAt: number; readonly rowId: string } | null {
  if (!rawCursor) return null;
  const colonIdx = rawCursor.indexOf(":");
  if (colonIdx <= 0) return null;
  const ts = Number.parseInt(rawCursor.slice(0, colonIdx), 10);
  const rowId = rawCursor.slice(colonIdx + 1);
  if (!Number.isFinite(ts) || ts < 0 || !rowId) return null;
  return { updatedAt: ts, rowId };
}

export interface BuildWorkBoardSnapshotOptions {
  readonly db?: DatabaseSync;
  readonly projectionDb?: WorkBoardProjectionPort | null;
  readonly homeDir?: string;
  readonly epoch?: number;
  readonly seq?: number;
  readonly nowMs?: number;
  readonly botId?: string;
  readonly bucket?: WorkBoardBucket;
  readonly search?: string;
  readonly cursor?: string;
  readonly limit?: number;
}

interface ProjectedAfRunInfo {
  readonly cardState: string;
  readonly desired: string;
  readonly waitingOn: string;
  readonly waitingKind: string | null;
  readonly retryAt: number | null;
  readonly pauseRequest: boolean;
}

interface ProjectedAfCardInfo {
  readonly cardState: string;
  readonly title: string | null;
}

interface AfProjectionLookup {
  readonly cardsByKey: ReadonlyMap<string, ProjectedAfCardInfo>;
  readonly cardsByRun: ReadonlyMap<string, ProjectedAfCardInfo>;
  readonly runsByKey: ReadonlyMap<string, ProjectedAfRunInfo>;
  readonly holdByProject: ReadonlyMap<string, "pause" | "cancel" | null>;
  readonly globalHoldMode: "pause" | "cancel" | null;
}

function emptyAfProjectionLookup(): AfProjectionLookup {
  return {
    cardsByKey: new Map(),
    cardsByRun: new Map(),
    runsByKey: new Map(),
    holdByProject: new Map(),
    globalHoldMode: null,
  };
}

function parseAfRunRowFields(
  rowJson: unknown,
  fallbackCardState: string,
  fallbackDesired: string,
): ProjectedAfRunInfo {
  const row =
    typeof rowJson === "object" && rowJson !== null ? (rowJson as Record<string, unknown>) : {};
  const waiting =
    typeof row.waiting === "object" && row.waiting !== null
      ? (row.waiting as Record<string, unknown>)
      : null;
  return {
    cardState: typeof row.card_state === "string" ? row.card_state : fallbackCardState,
    desired: typeof row.desired === "string" ? row.desired : fallbackDesired,
    waitingOn: typeof row.waiting_on === "string" ? row.waiting_on : "",
    waitingKind: typeof waiting?.kind === "string" ? waiting.kind : null,
    retryAt: normalizeEpochMs(waiting?.retry_at),
    pauseRequest: row.pause_request === true,
  };
}

function loadAfProjectionLookup(
  projectionDb?: WorkBoardProjectionPort | null,
  homeDir?: string,
): AfProjectionLookup {
  if (projectionDb?.isInitialized()) {
    const dump = projectionDb.dumpSnapshot();
    const cardsByKey = new Map<string, ProjectedAfCardInfo>();
    const cardsByRun = new Map<string, ProjectedAfCardInfo>();
    for (const c of dump.cards) {
      const info = { cardState: c.card_state, title: c.title };
      cardsByKey.set(`${c.project}:${c.key}`, info);
      if (c.run) {
        cardsByRun.set(`${c.project}:${c.run}`, info);
      }
    }
    const runsByKey = new Map<string, ProjectedAfRunInfo>();
    for (const r of dump.runs) {
      runsByKey.set(`${r.project}:${r.run}`, parseAfRunRowFields(r.row, r.card_state, r.desired));
    }
    const holdByProject = new Map<string, "pause" | "cancel" | null>();
    for (const p of dump.projects) {
      const meta = projectionDb.getBoardMeta(p.id);
      holdByProject.set(p.id, meta?.control?.hold?.mode ?? null);
    }
    let globalHoldMode: "pause" | "cancel" | null = null;
    const globalRaw = projectionDb.getMeta("global_json");
    if (globalRaw) {
      try {
        const parsed = JSON.parse(globalRaw) as { hold?: { mode?: "pause" | "cancel" } | null };
        globalHoldMode = parsed?.hold?.mode ?? null;
      } catch {
        globalHoldMode = null;
      }
    }
    return { cardsByKey, cardsByRun, runsByKey, holdByProject, globalHoldMode };
  }

  if (!homeDir) return emptyAfProjectionLookup();
  const dbPath = join(homeDir, "projection.db");
  if (!existsSync(dbPath)) return emptyAfProjectionLookup();

  let roDb: DatabaseSync | null = null;
  try {
    roDb = new DatabaseSync(dbPath, { readOnly: true });
    if (!hasTable(roDb, "cards") || !hasTable(roDb, "runs")) {
      return emptyAfProjectionLookup();
    }
    const cardsByKey = new Map<string, ProjectedAfCardInfo>();
    const cardsByRun = new Map<string, ProjectedAfCardInfo>();
    const cardRows = roDb
      .prepare("SELECT project, card_key, card_state, title, run FROM cards")
      .all() as Array<{
      readonly project: string;
      readonly card_key: string;
      readonly card_state: string;
      readonly title: string | null;
      readonly run: string | null;
    }>;
    for (const c of cardRows) {
      const info = { cardState: c.card_state, title: c.title };
      cardsByKey.set(`${c.project}:${c.card_key}`, info);
      if (c.run) {
        cardsByRun.set(`${c.project}:${c.run}`, info);
      }
    }
    const runsByKey = new Map<string, ProjectedAfRunInfo>();
    const runRows = roDb
      .prepare("SELECT project, run, card_state, desired, row_json FROM runs")
      .all() as Array<{
      readonly project: string;
      readonly run: string;
      readonly card_state: string;
      readonly desired: string;
      readonly row_json: string;
    }>;
    for (const r of runRows) {
      let parsedRow: unknown = {};
      try {
        parsedRow = JSON.parse(r.row_json);
      } catch {
        parsedRow = {};
      }
      runsByKey.set(
        `${r.project}:${r.run}`,
        parseAfRunRowFields(parsedRow, r.card_state, r.desired),
      );
    }
    const holdByProject = new Map<string, "pause" | "cancel" | null>();
    let globalHoldMode: "pause" | "cancel" | null = null;
    if (hasTable(roDb, "meta")) {
      const metaRows = roDb.prepare("SELECT key, value FROM meta").all() as Array<{
        readonly key: string;
        readonly value: string;
      }>;
      for (const m of metaRows) {
        if (m.key === "global_json") {
          try {
            const parsed = JSON.parse(m.value) as { hold?: { mode?: "pause" | "cancel" } | null };
            globalHoldMode = parsed?.hold?.mode ?? null;
          } catch {
            globalHoldMode = null;
          }
        } else if (m.key.startsWith("project_board_meta:")) {
          const projectId = m.key.slice("project_board_meta:".length);
          try {
            const parsed = JSON.parse(m.value) as {
              control?: { hold?: { mode?: "pause" | "cancel" } | null };
            };
            holdByProject.set(projectId, parsed?.control?.hold?.mode ?? null);
          } catch {
            holdByProject.set(projectId, null);
          }
        }
      }
    }
    return { cardsByKey, cardsByRun, runsByKey, holdByProject, globalHoldMode };
  } catch {
    return emptyAfProjectionLookup();
  } finally {
    roDb?.close();
  }
}

function deriveAfStopReason(input: {
  readonly globalHoldMode: "pause" | "cancel" | null;
  readonly projectHoldMode: "pause" | "cancel" | null;
  readonly cardState: string;
  readonly afRun?: ProjectedAfRunInfo;
}): StopReason | null {
  if (input.afRun?.waitingKind === "provider_backoff") {
    return {
      kind: "provider_backoff",
      retryAt: input.afRun.retryAt,
      autoResumeEligible: input.afRun.retryAt !== null,
    };
  }
  if (input.afRun?.waitingOn === "budget") {
    return { kind: "budget_halt", messageKo: "설정된 작업 토큰 예산 한도에 도달했습니다." };
  }
  if (
    input.globalHoldMode === "pause" ||
    input.projectHoldMode === "pause" ||
    input.afRun?.pauseRequest ||
    input.afRun?.desired === "paused" ||
    input.afRun?.desired === "held" ||
    input.cardState.toUpperCase() === "PAUSED"
  ) {
    return { kind: "human_hold", mode: "paused" };
  }
  return null;
}

export function buildWorkBoardSnapshot(opts: BuildWorkBoardSnapshotOptions): WorkBoardSnapshot {
  const nowMs = opts.nowMs ?? Date.now();
  const limit = Math.max(1, Math.min(opts.limit ?? 50, 200));
  const db = opts.db;

  if (!db || !hasTable(db, "bots")) {
    return WorkBoardSnapshotSchema.parse({
      kind: "snapshot",
      epoch: opts.epoch ?? 1,
      seq: opts.seq ?? 0,
      asOf: nowMs,
      workingCount: 0,
      needsYouCount: 0,
      bots: [],
      rows: [],
      nextCursor: null,
    });
  }

  const globalEstop = readEstopState(db);
  const revision = readBoardRevision(db, globalEstop);
  const epoch = opts.epoch ?? revision.epoch;
  const seq = opts.seq ?? revision.seq;
  const botRows = db
    .prepare(
      "SELECT bot_id, display_name, state FROM bots WHERE state != 'archived' ORDER BY created_at ASC, bot_id ASC LIMIT 200",
    )
    .all() as Array<{
    readonly bot_id: string;
    readonly display_name: string;
    readonly state: string;
  }>;
  const botStateById = new Map(botRows.map((b) => [b.bot_id, b.state]));

  const allRows: WorkBoardRow[] = [];

  if (hasTable(db, "bot_runs")) {
    const sealedRunIds = new Set<string>();
    if (hasTable(db, "bot_deliverables")) {
      const delivRows = db
        .prepare("SELECT DISTINCT run_id FROM bot_deliverables WHERE receipt_state = 'SEALED'")
        .all() as Array<{ readonly run_id: string }>;
      for (const d of delivRows) {
        sealedRunIds.add(d.run_id);
      }
    }

    const latestOutcomeByRun = new Map<
      string,
      { summary?: string; reasonCode?: string; retryAt?: number | null; capability?: string | null }
    >();
    if (hasTable(db, "bot_run_events")) {
      const evRows = db
        .prepare(
          `SELECT run_id, type, payload_json
             FROM bot_run_events
            WHERE type IN ('run.prompt', 'run.outcome', 'run.state_changed')
            ORDER BY seq DESC`,
        )
        .all() as Array<{
        readonly run_id: string;
        readonly type: string;
        readonly payload_json: string;
      }>;
      for (const ev of evRows) {
        let parsed: Record<string, unknown> | null = null;
        try {
          parsed = JSON.parse(ev.payload_json) as Record<string, unknown>;
        } catch {
          continue;
        }
        if (!parsed) continue;
        const cur = latestOutcomeByRun.get(ev.run_id) ?? {};
        if (ev.type === "run.outcome" && !cur.summary && typeof parsed.summary === "string") {
          cur.summary = parsed.summary;
        } else if (ev.type === "run.prompt" && !cur.summary && typeof parsed.prompt === "string") {
          cur.summary = parsed.prompt;
        } else if (ev.type === "run.state_changed") {
          const reasonCode = typeof parsed.reasonCode === "string" ? parsed.reasonCode : undefined;
          const meta =
            typeof parsed.metadata === "object" && parsed.metadata !== null
              ? (parsed.metadata as Record<string, unknown>)
              : undefined;
          if (!cur.reasonCode && reasonCode) cur.reasonCode = reasonCode;
          if (cur.retryAt === undefined && typeof meta?.retryAt === "number") {
            cur.retryAt = normalizeEpochMs(meta.retryAt);
          }
          if (!cur.capability && typeof meta?.capability === "string") {
            cur.capability = meta.capability;
          }
        }
        latestOutcomeByRun.set(ev.run_id, cur);
      }
    }

    const runs = db
      .prepare(
        `SELECT run_id, bot_id, domain, state, tokens_used, token_budget, updated_at
           FROM bot_runs
          ORDER BY updated_at DESC, rowid DESC`,
      )
      .all() as Array<{
      readonly run_id: string;
      readonly bot_id: string;
      readonly domain: string;
      readonly state: string;
      readonly tokens_used: number;
      readonly token_budget: number;
      readonly updated_at: number;
    }>;

    for (const run of runs) {
      const bucket = classifyBotRunBucket(run.state);
      const meta = latestOutcomeByRun.get(run.run_id);
      const botState = botStateById.get(run.bot_id) ?? "active";
      const stopReason = deriveBotStopReason({
        globalEstop,
        botState,
        runState: run.state,
        lastReasonCode: meta?.reasonCode,
        tokensUsed: Number(run.tokens_used),
        tokenBudget: Number(run.token_budget),
        retryAt: meta?.retryAt ?? null,
        missingCapability: meta?.capability ?? null,
      });
      const row: BotWorkRow = {
        truth: "bot",
        rowId: `bot:${run.run_id}`,
        bucket,
        botId: run.bot_id,
        runId: run.run_id,
        botRunState: run.state,
        deliverableSealed: sealedRunIds.has(run.run_id),
        title: (meta?.summary ?? `${run.domain} · ${run.run_id}`).slice(0, 160),
        unread: bucket === "needs_you",
        updatedAt: Number(run.updated_at),
        ...(stopReason ? { stopReason } : { stopReason: null }),
      };
      allRows.push(row);
    }
  }

  if (hasTable(db, "af_delegations")) {
    const afProjection = loadAfProjectionLookup(opts.projectionDb, opts.homeDir);
    const delegations = db
      .prepare(
        `SELECT delegation_id, bot_id, step_id, repo_id, af_run_id, status, observed_at
           FROM af_delegations
          ORDER BY COALESCE(observed_at, 0) DESC, delegation_id DESC`,
      )
      .all() as Array<{
      readonly delegation_id: string;
      readonly bot_id: string;
      readonly step_id: string;
      readonly repo_id: string;
      readonly af_run_id: string | null;
      readonly status: string;
      readonly observed_at: number | null;
    }>;
    for (const del of delegations) {
      const cardKey = `bot:${del.step_id}`;
      const projectedCard =
        afProjection.cardsByKey.get(`${del.repo_id}:${cardKey}`) ??
        (del.af_run_id
          ? afProjection.cardsByRun.get(`${del.repo_id}:${del.af_run_id}`)
          : undefined);
      const projectedRun = del.af_run_id
        ? afProjection.runsByKey.get(`${del.repo_id}:${del.af_run_id}`)
        : undefined;
      const cardState = projectedCard?.cardState ?? projectedRun?.cardState ?? "unprojected";
      const bucket = classifyAfCardBucket(cardState);
      const stopReason = deriveAfStopReason({
        globalHoldMode: afProjection.globalHoldMode,
        projectHoldMode: afProjection.holdByProject.get(del.repo_id) ?? null,
        cardState,
        afRun: projectedRun,
      });
      const row: AfWorkRow = {
        truth: "af",
        rowId: `af:${del.delegation_id}`,
        bucket,
        botId: del.bot_id,
        delegationId: del.delegation_id,
        projectId: del.repo_id,
        afRunId: del.af_run_id,
        cardKey,
        cardState,
        title: (
          projectedCard?.title ?? `${del.repo_id} · ${del.af_run_id ?? del.delegation_id}`
        ).slice(0, 160),
        unread: bucket === "needs_you",
        updatedAt: del.observed_at === null ? 0 : Number(del.observed_at),
        stopReason,
      };
      allRows.push(row);
    }
  }

  allRows.sort(compareRowsDesc);

  const botWorking = new Map<string, number>();
  const botNeedsYou = new Map<string, number>();
  let totalWorking = 0;
  let totalNeedsYou = 0;
  for (const row of allRows) {
    if (isActiveWorkingRow(row)) {
      totalWorking += 1;
      if (row.botId) {
        botWorking.set(row.botId, (botWorking.get(row.botId) ?? 0) + 1);
      }
    } else if (row.bucket === "needs_you") {
      totalNeedsYou += 1;
      if (row.botId) {
        botNeedsYou.set(row.botId, (botNeedsYou.get(row.botId) ?? 0) + 1);
      }
    }
  }

  const bots: BotTreeSummary[] = botRows.map((b) => {
    const workingCount = botWorking.get(b.bot_id) ?? 0;
    const needsYouCount = botNeedsYou.get(b.bot_id) ?? 0;
    return {
      botId: b.bot_id,
      displayName: b.display_name,
      workingCount,
      needsYouCount,
      activeRing: workingCount > 0,
      estopped: globalEstop.active || b.state === "estopped",
    };
  });

  const q = opts.search?.trim().toLowerCase() ?? "";
  const cursor = parseCursor(opts.cursor);
  const filtered = allRows.filter((row) => {
    if (opts.botId && row.botId !== opts.botId) return false;
    if (opts.bucket && row.bucket !== opts.bucket) return false;
    if (q && !row.title.toLowerCase().includes(q) && !row.rowId.toLowerCase().includes(q)) {
      return false;
    }
    if (cursor) {
      if (row.updatedAt > cursor.updatedAt) return false;
      if (row.updatedAt === cursor.updatedAt && row.rowId >= cursor.rowId) return false;
    }
    return true;
  });

  const pageRows = filtered.slice(0, limit);
  const lastRow = pageRows[pageRows.length - 1];
  const nextCursor =
    filtered.length > limit && lastRow ? `${lastRow.updatedAt}:${lastRow.rowId}` : null;

  return WorkBoardSnapshotSchema.parse({
    kind: "snapshot",
    epoch,
    seq,
    asOf: nowMs,
    workingCount: totalWorking,
    needsYouCount: totalNeedsYou,
    bots,
    rows: pageRows,
    nextCursor,
  });
}
