import type { DatabaseSync } from "node:sqlite";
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

export function classifyAfCardBucket(cardState: string): WorkBoardBucket {
  const upper = cardState.trim().toUpperCase();
  if (
    upper === "NEEDS_YOU" ||
    upper === "BLOCKED" ||
    upper === "READY_TO_MERGE" ||
    upper === "PR_OPEN"
  ) {
    return "needs_you";
  }
  if (upper === "WORKING" || upper === "ABORTING" || upper === "RUNNING" || upper === "SUBMITTED") {
    return "in_progress";
  }
  if (upper === "QUEUED" || upper === "IDLE" || upper === "PAUSED" || upper === "PENDING") {
    return "planned";
  }
  return "closed";
}

export function classifyBotRunBucket(botRunState: string): WorkBoardBucket {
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
    const retryAt = input.retryAt ?? null;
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
  readonly epoch?: number;
  readonly seq?: number;
  readonly nowMs?: number;
  readonly botId?: string;
  readonly bucket?: WorkBoardBucket;
  readonly search?: string;
  readonly cursor?: string;
  readonly limit?: number;
}

export function buildWorkBoardSnapshot(opts: BuildWorkBoardSnapshotOptions): WorkBoardSnapshot {
  const nowMs = opts.nowMs ?? Date.now();
  const epoch = opts.epoch ?? 1;
  const seq = opts.seq ?? 0;
  const limit = Math.max(1, Math.min(opts.limit ?? 50, 200));
  const db = opts.db;

  if (!db || !hasTable(db, "bots")) {
    return WorkBoardSnapshotSchema.parse({
      kind: "snapshot",
      epoch,
      seq,
      asOf: nowMs,
      workingCount: 0,
      needsYouCount: 0,
      bots: [],
      rows: [],
      nextCursor: null,
    });
  }

  const globalEstop = readEstopState(db);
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
            ORDER BY seq DESC
            LIMIT 500`,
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
            cur.retryAt = meta.retryAt;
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
          ORDER BY updated_at DESC, rowid DESC
          LIMIT 250`,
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
    const delegations = db
      .prepare(
        `SELECT delegation_id, bot_id, step_id, repo_id, af_run_id, status, observed_at
           FROM af_delegations
          ORDER BY COALESCE(observed_at, 0) DESC, delegation_id DESC
          LIMIT 250`,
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
      const bucket = classifyAfCardBucket(del.status);
      const row: AfWorkRow = {
        truth: "af",
        rowId: `af:${del.delegation_id}`,
        bucket,
        botId: del.bot_id,
        delegationId: del.delegation_id,
        projectId: del.repo_id,
        afRunId: del.af_run_id,
        cardKey: `bot:${del.step_id}`,
        cardState: del.status,
        title: `${del.repo_id} · ${del.af_run_id ?? del.delegation_id}`,
        unread: bucket === "needs_you",
        updatedAt: del.observed_at === null ? nowMs : Number(del.observed_at),
        stopReason: null,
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
    if (row.bucket === "in_progress") {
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
