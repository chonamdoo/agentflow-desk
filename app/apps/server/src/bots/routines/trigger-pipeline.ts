import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { z } from "zod";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

export const MAX_TRIGGER_PAYLOAD_BYTES = 262_144;
export const DEDUP_WINDOW_MS = 24 * 60 * 60_000;
export const MAX_WEBHOOK_SKEW_MS = 5 * 60_000;
export const WEBHOOK_RATE_LIMIT_PER_MIN = 10;
export const SENDER_RATE_LIMIT_PER_MIN = 5;
export const MAX_ROUTINE_INFLIGHT = 3;
export const PRECHECK_FAIL_CAP = 3;
const MAX_BLOBS = 256;
const MAX_DEDUP_ENTRIES = 4096;
const MAX_RATE_BUCKETS = 1024;
const MAX_TICKS = 2000;

const INTERNAL_DISABLE_DEDUP = Symbol("trigger_disable_dedup");

function assertVitestOnly(): void {
  if (process.env.VITEST !== "true") {
    throw new Error("TriggerPipeline test override is forbidden outside VITEST");
  }
}

export const TriggerSourceSchema = z.enum([
  "webhook",
  "mcp_event",
  "email",
  "channel",
  "watch",
  "schedule",
  "manual",
]);

export type TriggerSource = z.infer<typeof TriggerSourceSchema>;

export const TriggerEnvelopeSchema = z
  .object({
    triggerId: z.string().min(1).max(128),
    routineId: z.string().min(1).max(128),
    source: TriggerSourceSchema,
    receivedAt: z.number().int().nonnegative(),
    dedupKey: z.string().min(1).max(256),
    auth: z
      .object({
        method: z.enum(["hmac", "dmarc", "pairing", "mcp_session", "none"]),
        verified: z.boolean(),
      })
      .strict(),
    trust: z.enum(["trusted", "untrusted"]),
    payloadRef: z
      .string()
      .regex(/^[0-9a-f]{64}$/)
      .nullable(),
    payloadBytes: z.number().int().nonnegative().max(MAX_TRIGGER_PAYLOAD_BYTES),
  })
  .strict();

export type TriggerEnvelope = z.infer<typeof TriggerEnvelopeSchema>;

export interface RoutineConfig {
  routineId: string;
  botId: string;
  routineRev?: number;
  instruction: string;
  authorityCeiling: number;
  webhookSecret?: string;
  hasPrecheck?: boolean;
  precheckRef?: string;
  allowUnpairedChannel?: boolean;
  state: "enabled" | "paused" | "needs_you";
}

export interface PersistedRoutineRuntimeState {
  routineId: string;
  botId?: string | null;
  lastPrecheckSha256: string | null;
  consecutivePrecheckFailures: number;
  state: RoutineConfig["state"];
}

export type PrecheckExecutionResult =
  | { ok: true; stdoutSha256: string }
  | { ok: false; reason: "timeout" | "nonzero_exit" | "output_limit" | "error"; detail?: string };

export type PrecheckExecutor = (
  routine: RoutineConfig,
  envelope: TriggerEnvelope,
  signal?: AbortSignal,
) => Promise<PrecheckExecutionResult>;

export interface FramedTurnInput {
  instructionBlock: string;
  externalDataBlock: string | null;
  delimiterToken: string | null;
  taint: 0 | 1;
  authorityCeiling: number;
}

export interface IncomingTriggerRequest {
  triggerId: string;
  routineId: string;
  source: TriggerSource;
  dedupKey: string;
  timestampMs?: number;
  senderId?: string;
  payloadText?: string;
  hmacSignatureHex?: string;
  dmarcAligned?: boolean;
  pairedOwner?: boolean;
  mcpSessionVerified?: boolean;
  signal?: AbortSignal;
}

export type TriggerTickResultKind =
  | "quiet_skip"
  | "run"
  | "missed"
  | "deferred"
  | "precheck_error"
  | "rate_limited"
  | "deduped";

export interface TriggerTickRecord {
  routineId: string;
  tickId: string;
  at: number;
  result: TriggerTickResultKind;
  runId: string | null;
}

export type TriggerIngestOutcome =
  | {
      accepted: true;
      result: "run";
      envelope: TriggerEnvelope;
      turnInput: FramedTurnInput;
      runId: string;
    }
  | {
      accepted: true;
      result: "quiet_skip";
      envelope: TriggerEnvelope;
    }
  | {
      accepted: false;
      status: 401 | 404 | 409 | 413 | 429 | 500;
      code:
        | "routine_not_found"
        | "routine_not_enabled"
        | "invalid_signature"
        | "auth_failed"
        | "payload_too_large"
        | "deduped"
        | "rate_limited"
        | "inflight_limit"
        | "precheck_error"
        | "queue_failed"
        | "subscription_aborted";
      routineState?: "enabled" | "paused" | "needs_you";
    };

export interface TriggerDedupStorePort {
  hasActiveDedupKey(key: string, now: number): boolean;
  pruneExpiredDedup(now: number): void;
  getRoutineState(routineId: string, botId?: string): PersistedRoutineRuntimeState | undefined;
  saveRoutineState(state: PersistedRoutineRuntimeState): void;
  deleteRoutineState?(routineId: string, botId?: string): void;
  commitOutcome(input: {
    dedupKeys: readonly string[];
    expiresAt: number;
    routineState: PersistedRoutineRuntimeState;
    tick: TriggerTickRecord;
  }): void;
  recordTick(tick: TriggerTickRecord): void;
  listTicks(routineId?: string): TriggerTickRecord[];
}

function hasColumn(db: DatabaseSync, table: string, column: string): boolean {
  const cols = db.prepare(`PRAGMA table_info(${table})`).all() as Array<{ name?: string }>;
  return cols.some((col) => col.name === column);
}

function hasTable(db: DatabaseSync, table: string): boolean {
  return Boolean(
    db.prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?").get(table),
  );
}

export class SqliteTriggerDedupStore implements TriggerDedupStorePort {
  private readonly db: DatabaseSync;
  private readonly ownsDb: boolean;
  private closed = false;

  constructor(dbOrPath: DatabaseSync | string, opts: { readonly skipSchemaInit?: boolean } = {}) {
    if (typeof dbOrPath === "string") {
      this.db = new DatabaseSync(dbOrPath);
      this.ownsDb = true;
    } else {
      this.db = dbOrPath;
      this.ownsDb = false;
    }
    bootstrapBotSchemaIfMissing(
      this.db,
      ["trigger_dedup_keys", "trigger_routine_state", "trigger_ticks"],
      (database) => {
        database.exec(`
          CREATE TABLE IF NOT EXISTS trigger_dedup_keys (
            dedup_key TEXT PRIMARY KEY,
            expires_at INTEGER NOT NULL
          );
          CREATE TABLE IF NOT EXISTS trigger_routine_state (
            routine_id TEXT PRIMARY KEY,
            bot_id TEXT,
            last_precheck_sha256 TEXT,
            consecutive_precheck_failures INTEGER NOT NULL DEFAULT 0,
            state TEXT NOT NULL CHECK (state IN ('enabled', 'paused', 'needs_you'))
          );
          CREATE TABLE IF NOT EXISTS trigger_ticks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            routine_id TEXT NOT NULL,
            tick_id TEXT NOT NULL,
            at INTEGER NOT NULL,
            result TEXT NOT NULL,
            run_id TEXT
          );
        `);
      },
      { skipSchemaInit: opts.skipSchemaInit },
    );
    if (!opts.skipSchemaInit && hasTable(this.db, "trigger_routine_state")) {
      if (!hasColumn(this.db, "trigger_routine_state", "bot_id")) {
        this.db.exec("ALTER TABLE trigger_routine_state ADD COLUMN bot_id TEXT");
      }
      this.backfillLegacyRoutineBotIds();
    }
  }

  private backfillLegacyRoutineBotIds(): void {
    const nullRows = this.db
      .prepare("SELECT routine_id FROM trigger_routine_state WHERE bot_id IS NULL")
      .all() as Array<{ routine_id: string }>;
    if (nullRows.length === 0) return;
    const hasRoutines = hasTable(this.db, "bot_routines");
    const hasWatchCursors = hasTable(this.db, "bot_watch_cursors");
    if (!hasRoutines && !hasWatchCursors) return;
    const updateStmt = this.db.prepare(
      "UPDATE trigger_routine_state SET bot_id = ? WHERE routine_id = ? AND bot_id IS NULL",
    );
    for (const row of nullRows) {
      const owners = new Set<string>();
      if (hasRoutines) {
        const rOwners = this.db
          .prepare("SELECT DISTINCT bot_id FROM bot_routines WHERE routine_id = ?")
          .all(row.routine_id) as Array<{ bot_id: string }>;
        for (const o of rOwners) owners.add(o.bot_id);
      }
      if (hasWatchCursors) {
        const wOwners = this.db
          .prepare("SELECT DISTINCT bot_id FROM bot_watch_cursors WHERE routine_id = ?")
          .all(row.routine_id) as Array<{ bot_id: string }>;
        for (const o of wOwners) owners.add(o.bot_id);
      }
      if (owners.size === 1) {
        const onlyBotId = [...owners][0];
        if (onlyBotId) updateStmt.run(onlyBotId, row.routine_id);
      }
    }
  }

  hasActiveDedupKey(key: string, now: number): boolean {
    const row = this.db
      .prepare("SELECT expires_at FROM trigger_dedup_keys WHERE dedup_key = ?")
      .get(key) as { expires_at: number } | undefined;
    if (!row) return false;
    if (row.expires_at <= now) {
      this.db.prepare("DELETE FROM trigger_dedup_keys WHERE dedup_key = ?").run(key);
      return false;
    }
    return true;
  }

  pruneExpiredDedup(now: number): void {
    this.db.prepare("DELETE FROM trigger_dedup_keys WHERE expires_at <= ?").run(now);
  }

  getRoutineState(routineId: string, botId?: string): PersistedRoutineRuntimeState | undefined {
    const row = (
      botId
        ? this.db
            .prepare(
              "SELECT routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state FROM trigger_routine_state WHERE routine_id = ? AND (bot_id = ? OR bot_id IS NULL)",
            )
            .get(routineId, botId)
        : this.db
            .prepare(
              "SELECT routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state FROM trigger_routine_state WHERE routine_id = ?",
            )
            .get(routineId)
    ) as
      | {
          routine_id: string;
          bot_id: string | null;
          last_precheck_sha256: string | null;
          consecutive_precheck_failures: number;
          state: RoutineConfig["state"];
        }
      | undefined;
    if (!row) return undefined;
    return {
      routineId: row.routine_id,
      botId: row.bot_id,
      lastPrecheckSha256: row.last_precheck_sha256,
      consecutivePrecheckFailures: row.consecutive_precheck_failures,
      state: row.state,
    };
  }

  saveRoutineState(state: PersistedRoutineRuntimeState): void {
    this.db
      .prepare(
        `INSERT INTO trigger_routine_state(routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(routine_id) DO UPDATE SET
           bot_id = COALESCE(excluded.bot_id, trigger_routine_state.bot_id),
           last_precheck_sha256 = excluded.last_precheck_sha256,
           consecutive_precheck_failures = excluded.consecutive_precheck_failures,
           state = excluded.state`,
      )
      .run(
        state.routineId,
        state.botId ?? null,
        state.lastPrecheckSha256,
        state.consecutivePrecheckFailures,
        state.state,
      );
  }

  deleteRoutineState(routineId: string, botId?: string): void {
    if (botId) {
      this.db
        .prepare(
          "DELETE FROM trigger_routine_state WHERE routine_id = ? AND (bot_id = ? OR bot_id IS NULL)",
        )
        .run(routineId, botId);
      return;
    }
    this.db.prepare("DELETE FROM trigger_routine_state WHERE routine_id = ?").run(routineId);
  }

  commitOutcome(input: {
    dedupKeys: readonly string[];
    expiresAt: number;
    routineState: PersistedRoutineRuntimeState;
    tick: TriggerTickRecord;
  }): void {
    const insKey = this.db.prepare(
      "INSERT INTO trigger_dedup_keys(dedup_key, expires_at) VALUES (?, ?) ON CONFLICT(dedup_key) DO UPDATE SET expires_at = excluded.expires_at",
    );
    this.db.exec("SAVEPOINT trigger_commit;");
    try {
      for (const k of input.dedupKeys) {
        insKey.run(k, input.expiresAt);
      }
      this.saveRoutineState(input.routineState);
      this.recordTick(input.tick);
      this.db.exec("RELEASE SAVEPOINT trigger_commit;");
    } catch (err) {
      this.db.exec("ROLLBACK TO SAVEPOINT trigger_commit;");
      this.db.exec("RELEASE SAVEPOINT trigger_commit;");
      throw err;
    }
  }

  recordTick(tick: TriggerTickRecord): void {
    this.db
      .prepare(
        "INSERT INTO trigger_ticks(routine_id, tick_id, at, result, run_id) VALUES (?, ?, ?, ?, ?)",
      )
      .run(tick.routineId, tick.tickId, tick.at, tick.result, tick.runId);
  }

  listTicks(routineId?: string): TriggerTickRecord[] {
    const rows = (
      routineId
        ? this.db
            .prepare(
              "SELECT routine_id, tick_id, at, result, run_id FROM trigger_ticks WHERE routine_id = ? ORDER BY id ASC",
            )
            .all(routineId)
        : this.db
            .prepare(
              "SELECT routine_id, tick_id, at, result, run_id FROM trigger_ticks ORDER BY id ASC",
            )
            .all()
    ) as Array<{
      routine_id: string;
      tick_id: string;
      at: number;
      result: TriggerTickResultKind;
      run_id: string | null;
    }>;
    return rows.map((r) => ({
      routineId: r.routine_id,
      tickId: r.tick_id,
      at: r.at,
      result: r.result,
      runId: r.run_id,
    }));
  }

  close(): void {
    if (!this.closed && this.ownsDb && this.db.isOpen) {
      this.closed = true;
      this.db.close();
    }
  }
}

export interface TriggerOutboxBridgePort {
  enqueueOccurrenceAtomic(input: {
    readonly botId: string;
    readonly routineId: string;
    readonly routineRev: number;
    readonly source: TriggerSource;
    readonly externalOccurrenceKey: string;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly payload: unknown;
    readonly nowMs: number;
  }): {
    readonly occurrenceId: string;
    readonly runId: string;
    readonly deduplicated: boolean;
    readonly deliveryId: string;
  };
}

export interface TriggerPipelineOptions {
  now?: () => number;
  precheck?: PrecheckExecutor;
  store?: TriggerDedupStorePort;
  outbox?: TriggerOutboxBridgePort;
  subscriptions?: {
    abortRoutine(routineId: string, reason?: string): number;
  };
  onRunQueued?: (
    runId: string,
    envelope: TriggerEnvelope,
    turnInput: FramedTurnInput,
  ) => void | Promise<void>;
}

interface InternalTriggerPipelineOptions extends TriggerPipelineOptions {
  [INTERNAL_DISABLE_DEDUP]?: boolean;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function timingSafeHexEqual(aHex: string, bHex: string): boolean {
  if (!/^[0-9a-f]+$/i.test(aHex) || !/^[0-9a-f]+$/i.test(bHex)) return false;
  if (aHex.length !== bHex.length) return false;
  const a = Buffer.from(aHex.toLowerCase(), "hex");
  const b = Buffer.from(bHex.toLowerCase(), "hex");
  if (a.length !== b.length) return false;
  return timingSafeEqual(a, b);
}

export function computeWebhookHmacHex(
  secret: string,
  payload: string,
  timestampMs: number,
  dedupKey: string,
): string {
  return createHmac("sha256", secret)
    .update(`${timestampMs}.${dedupKey}.${payload}`, "utf8")
    .digest("hex");
}

export function frameExternalData(input: {
  instruction: string;
  source: TriggerSource;
  trust: "trusted" | "untrusted";
  routineAuthorityCeiling: number;
  payloadText: string | null;
  payloadSha256: string | null;
  delimiterToken?: string;
}): FramedTurnInput {
  const taint: 0 | 1 = input.trust === "untrusted" ? 1 : 0;
  const authorityCeiling =
    taint === 1 ? Math.min(input.routineAuthorityCeiling, 1) : input.routineAuthorityCeiling;

  if (input.payloadText === null) {
    return {
      instructionBlock: input.instruction,
      externalDataBlock: null,
      delimiterToken: null,
      taint,
      authorityCeiling,
    };
  }
  const delimiterToken = input.delimiterToken ?? randomBytes(16).toString("hex");
  const escaped = input.payloadText
    .replaceAll(delimiterToken, "[ESCAPED_BOUNDARY]")
    .replace(/<\s*\/?\s*external_data\b/gi, (m) => `[ESCAPED_${m.replace(/^<\s*/, "")}]`)
    .replace(/&lt;\s*\/?\s*external_data\b/gi, "[ESCAPED_ENTITY_external_data]");
  const sha = input.payloadSha256 ?? sha256Hex(input.payloadText);
  const externalDataBlock = `<external_data boundary="${delimiterToken}" source="${input.source}" trust="${input.trust}" sha256="${sha}">\n${escaped}\n</external_data boundary="${delimiterToken}">`;
  return {
    instructionBlock: input.instruction,
    externalDataBlock,
    delimiterToken,
    taint,
    authorityCeiling,
  };
}

interface RoutineRuntimeState {
  config: RoutineConfig;
  lastPrecheckSha256: string | null;
  consecutivePrecheckFailures: number;
  inFlightRunIds: Set<string>;
}

export class TriggerPipeline {
  private readonly routines = new Map<string, RoutineRuntimeState>();
  private readonly dedupSeen = new Map<string, number>();
  private readonly inFlightDedupKeys = new Set<string>();
  private readonly rateBuckets = new Map<string, number[]>();
  private readonly blobs = new Map<string, string>();
  private readonly ticks: TriggerTickRecord[] = [];
  private readonly store: TriggerDedupStorePort | undefined;
  private readonly disableDedup: boolean;
  private readonly now: () => number;
  private runSeq = 0;

  constructor(private readonly opts: TriggerPipelineOptions = {}) {
    const internal = opts as InternalTriggerPipelineOptions;
    this.now = opts.now ?? Date.now;
    this.store = opts.store;
    this.disableDedup = internal[INTERNAL_DISABLE_DEDUP] === true;
  }

  registerRoutine(config: RoutineConfig): void {
    const persisted = this.store?.getRoutineState(config.routineId, config.botId);
    const runtime: RoutineRuntimeState = {
      config: {
        ...config,
        state: persisted ? persisted.state : config.state,
      },
      lastPrecheckSha256: persisted ? persisted.lastPrecheckSha256 : null,
      consecutivePrecheckFailures: persisted ? persisted.consecutivePrecheckFailures : 0,
      inFlightRunIds: new Set(),
    };
    this.routines.set(config.routineId, runtime);
    if (!persisted?.botId && this.store) {
      this.store.saveRoutineState({
        routineId: config.routineId,
        botId: config.botId,
        lastPrecheckSha256: runtime.lastPrecheckSha256,
        consecutivePrecheckFailures: runtime.consecutivePrecheckFailures,
        state: runtime.config.state,
      });
    }
  }

  setRoutineState(routineId: string, state: RoutineConfig["state"]): boolean {
    const st = this.routines.get(routineId);
    if (!st) return false;
    st.config.state = state;
    this.store?.saveRoutineState({
      routineId,
      botId: st.config.botId,
      lastPrecheckSha256: st.lastPrecheckSha256,
      consecutivePrecheckFailures: st.consecutivePrecheckFailures,
      state,
    });
    if (state !== "enabled") {
      this.opts.subscriptions?.abortRoutine(
        routineId,
        state === "paused" ? "routine_paused" : "routine_needs_you",
      );
    }
    return true;
  }

  deleteRoutine(routineId: string): boolean {
    const existing = this.routines.get(routineId);
    const existed = this.routines.delete(routineId);
    this.store?.deleteRoutineState?.(routineId, existing?.config.botId);
    this.opts.subscriptions?.abortRoutine(routineId, "routine_deleted");
    return existed;
  }

  getRoutine(routineId: string): RoutineConfig | undefined {
    const st = this.routines.get(routineId);
    return st ? { ...st.config } : undefined;
  }

  completeRun(routineId: string, runId: string): void {
    this.routines.get(routineId)?.inFlightRunIds.delete(runId);
  }

  getBlob(sha256: string): string | undefined {
    return this.blobs.get(sha256);
  }

  getTicks(routineId?: string): TriggerTickRecord[] {
    if (this.store) return this.store.listTicks(routineId);
    return routineId ? this.ticks.filter((t) => t.routineId === routineId) : [...this.ticks];
  }

  async ingest(req: IncomingTriggerRequest): Promise<TriggerIngestOutcome> {
    if (req.signal?.aborted) {
      return { accepted: false, status: 409, code: "subscription_aborted" };
    }
    const state = this.routines.get(req.routineId);
    if (!state) {
      return { accepted: false, status: 404, code: "routine_not_found" };
    }
    if (state.config.state !== "enabled") {
      return {
        accepted: false,
        status: 409,
        code: "routine_not_enabled",
        routineState: state.config.state,
      };
    }

    const payloadText = req.payloadText ?? null;
    const payloadBytes = payloadText === null ? 0 : Buffer.byteLength(payloadText, "utf8");
    if (payloadBytes > MAX_TRIGGER_PAYLOAD_BYTES) {
      return { accepted: false, status: 413, code: "payload_too_large" };
    }

    const now = this.now();
    const authCheck = this.verifyAuth(req, state.config, payloadText ?? "", now);
    if (!authCheck.ok) {
      return { accepted: false, status: 401, code: authCheck.code };
    }

    this.pruneExpiredDedup(now);
    const dedupKeys = [`${req.routineId}:k:${req.dedupKey}`];
    if (req.source === "webhook" && req.hmacSignatureHex) {
      dedupKeys.push(`${req.routineId}:sig:${req.hmacSignatureHex.toLowerCase()}`);
    }
    if (!this.disableDedup && this.isDeduped(dedupKeys, now)) {
      this.recordTick(req.routineId, req.triggerId, now, "deduped", null);
      return { accepted: false, status: 409, code: "deduped" };
    }

    if (state.inFlightRunIds.size >= MAX_ROUTINE_INFLIGHT) {
      this.recordTick(req.routineId, req.triggerId, now, "rate_limited", null);
      return { accepted: false, status: 429, code: "inflight_limit" };
    }

    if (!this.checkRateLimit(req, now)) {
      this.recordTick(req.routineId, req.triggerId, now, "rate_limited", null);
      return { accepted: false, status: 429, code: "rate_limited" };
    }

    let payloadRef: string | null = null;
    if (payloadText !== null) {
      payloadRef = sha256Hex(payloadText);
      this.storeBlobBounded(payloadRef, payloadText);
    }

    const envelope = TriggerEnvelopeSchema.parse({
      triggerId: req.triggerId,
      routineId: req.routineId,
      source: req.source,
      receivedAt: now,
      dedupKey: req.dedupKey,
      auth: authCheck.auth,
      trust: authCheck.trust,
      payloadRef,
      payloadBytes,
    });

    this.runSeq += 1;
    const runId = `run_${req.routineId}_${this.runSeq}_${randomBytes(6).toString("hex")}`;
    state.inFlightRunIds.add(runId);
    if (!this.disableDedup) {
      for (const k of dedupKeys) this.inFlightDedupKeys.add(k);
    }

    try {
      let nextPrecheckSha256 = state.lastPrecheckSha256;
      if (state.config.hasPrecheck) {
        let precheckRes: PrecheckExecutionResult;
        if (!this.opts.precheck) {
          precheckRes = { ok: false, reason: "error" };
        } else {
          try {
            precheckRes = await this.opts.precheck(state.config, envelope, req.signal);
          } catch {
            precheckRes = { ok: false, reason: "error" };
          }
        }
        if (req.signal?.aborted) {
          state.inFlightRunIds.delete(runId);
          return { accepted: false, status: 409, code: "subscription_aborted" };
        }
        if (!precheckRes.ok) {
          state.inFlightRunIds.delete(runId);
          return this.failPrecheck(state, req.triggerId, this.now());
        }
        if (state.config.state !== "enabled") {
          state.inFlightRunIds.delete(runId);
          return {
            accepted: false,
            status: 409,
            code: "routine_not_enabled",
            routineState: state.config.state,
          };
        }
        if (
          state.lastPrecheckSha256 !== null &&
          timingSafeHexEqual(state.lastPrecheckSha256, precheckRes.stdoutSha256)
        ) {
          state.inFlightRunIds.delete(runId);
          state.consecutivePrecheckFailures = 0;
          const skipAt = this.now();
          const tick: TriggerTickRecord = {
            routineId: req.routineId,
            tickId: req.triggerId,
            at: skipAt,
            result: "quiet_skip",
            runId: null,
          };
          this.commitOutcome(dedupKeys, now + DEDUP_WINDOW_MS, state, tick);
          return { accepted: true, result: "quiet_skip", envelope };
        }
        nextPrecheckSha256 = precheckRes.stdoutSha256;
      }

      const turnInput = frameExternalData({
        instruction: state.config.instruction,
        source: envelope.source,
        trust: envelope.trust,
        routineAuthorityCeiling: state.config.authorityCeiling,
        payloadText,
        payloadSha256: payloadRef,
      });

      if (req.signal?.aborted) {
        state.inFlightRunIds.delete(runId);
        return { accepted: false, status: 409, code: "subscription_aborted" };
      }

      let effectiveRunId = runId;
      if (this.opts.outbox) {
        try {
          const enqueued = this.opts.outbox.enqueueOccurrenceAtomic({
            botId: state.config.botId,
            routineId: state.config.routineId,
            routineRev: state.config.routineRev ?? 1,
            source: envelope.source,
            externalOccurrenceKey: `${envelope.triggerId}:${req.dedupKey}`,
            taint: turnInput.taint,
            authorityCeiling: turnInput.authorityCeiling,
            payload: { envelope, turnInput },
            nowMs: this.now(),
          });
          if (enqueued.deduplicated) {
            state.inFlightRunIds.delete(runId);
            const dedupTick: TriggerTickRecord = {
              routineId: req.routineId,
              tickId: req.triggerId,
              at: this.now(),
              result: "deduped",
              runId: enqueued.runId,
            };
            this.commitOutcome(dedupKeys, now + DEDUP_WINDOW_MS, state, dedupTick);
            return { accepted: false, status: 409, code: "deduped" };
          }
          if (enqueued.runId !== runId) {
            state.inFlightRunIds.delete(runId);
            state.inFlightRunIds.add(enqueued.runId);
            effectiveRunId = enqueued.runId;
          }
        } catch {
          state.inFlightRunIds.delete(runId);
          return { accepted: false, status: 500, code: "queue_failed" };
        }
      }

      try {
        await this.opts.onRunQueued?.(effectiveRunId, envelope, turnInput);
      } catch {
        state.inFlightRunIds.delete(effectiveRunId);
        return { accepted: false, status: 500, code: "queue_failed" };
      }

      state.consecutivePrecheckFailures = 0;
      state.lastPrecheckSha256 = nextPrecheckSha256;
      const runTick: TriggerTickRecord = {
        routineId: req.routineId,
        tickId: req.triggerId,
        at: this.now(),
        result: "run",
        runId: effectiveRunId,
      };
      this.commitOutcome(dedupKeys, now + DEDUP_WINDOW_MS, state, runTick);
      return { accepted: true, result: "run", envelope, turnInput, runId: effectiveRunId };
    } finally {
      for (const k of dedupKeys) this.inFlightDedupKeys.delete(k);
    }
  }

  private isDeduped(keys: readonly string[], now: number): boolean {
    for (const k of keys) {
      if (this.inFlightDedupKeys.has(k)) return true;
      const memExp = this.dedupSeen.get(k);
      if (memExp !== undefined && memExp > now) return true;
      if (this.store?.hasActiveDedupKey(k, now)) return true;
    }
    return false;
  }

  private commitOutcome(
    dedupKeys: readonly string[],
    expiresAt: number,
    state: RoutineRuntimeState,
    tick: TriggerTickRecord,
  ): void {
    const persistedState: PersistedRoutineRuntimeState = {
      routineId: state.config.routineId,
      botId: state.config.botId,
      lastPrecheckSha256: state.lastPrecheckSha256,
      consecutivePrecheckFailures: state.consecutivePrecheckFailures,
      state: state.config.state,
    };
    if (this.store) {
      this.store.commitOutcome({
        dedupKeys: this.disableDedup ? [] : dedupKeys,
        expiresAt,
        routineState: persistedState,
        tick,
      });
    }
    if (!this.disableDedup) {
      this.recordDedupKeysInMemory(dedupKeys, expiresAt);
    }
    this.appendTickInMemory(tick);
  }

  private failPrecheck(
    state: RoutineRuntimeState,
    triggerId: string,
    now: number,
  ): TriggerIngestOutcome {
    state.consecutivePrecheckFailures += 1;
    if (state.consecutivePrecheckFailures >= PRECHECK_FAIL_CAP) {
      state.config.state = "needs_you";
    }
    this.store?.saveRoutineState({
      routineId: state.config.routineId,
      botId: state.config.botId,
      lastPrecheckSha256: state.lastPrecheckSha256,
      consecutivePrecheckFailures: state.consecutivePrecheckFailures,
      state: state.config.state,
    });
    this.recordTick(state.config.routineId, triggerId, now, "precheck_error", null);
    return {
      accepted: false,
      status: 500,
      code: "precheck_error",
      routineState: state.config.state,
    };
  }

  private verifyAuth(
    req: IncomingTriggerRequest,
    config: RoutineConfig,
    payloadText: string,
    now: number,
  ):
    | { ok: true; auth: TriggerEnvelope["auth"]; trust: "trusted" | "untrusted" }
    | { ok: false; code: "invalid_signature" | "auth_failed" } {
    switch (req.source) {
      case "webhook": {
        if (!config.webhookSecret || !req.hmacSignatureHex || req.timestampMs === undefined) {
          return { ok: false, code: "invalid_signature" };
        }
        if (
          !Number.isFinite(req.timestampMs) ||
          Math.abs(now - req.timestampMs) > MAX_WEBHOOK_SKEW_MS
        ) {
          return { ok: false, code: "invalid_signature" };
        }
        const expected = computeWebhookHmacHex(
          config.webhookSecret,
          payloadText,
          req.timestampMs,
          req.dedupKey,
        );
        if (!timingSafeHexEqual(expected, req.hmacSignatureHex)) {
          return { ok: false, code: "invalid_signature" };
        }
        return { ok: true, auth: { method: "hmac", verified: true }, trust: "untrusted" };
      }
      case "email": {
        if (req.dmarcAligned !== true) {
          return { ok: false, code: "auth_failed" };
        }
        return { ok: true, auth: { method: "dmarc", verified: true }, trust: "untrusted" };
      }
      case "channel": {
        if (req.pairedOwner !== true && config.allowUnpairedChannel !== true) {
          return { ok: false, code: "auth_failed" };
        }
        const trust = req.pairedOwner === true ? "trusted" : "untrusted";
        return {
          ok: true,
          auth: { method: "pairing", verified: req.pairedOwner === true },
          trust,
        };
      }
      case "mcp_event": {
        if (req.mcpSessionVerified !== true) {
          return { ok: false, code: "auth_failed" };
        }
        return { ok: true, auth: { method: "mcp_session", verified: true }, trust: "untrusted" };
      }
      case "watch":
        return { ok: true, auth: { method: "none", verified: true }, trust: "untrusted" };
      case "schedule":
      case "manual":
        return { ok: true, auth: { method: "none", verified: true }, trust: "trusted" };
    }
  }

  private checkRateLimit(req: IncomingTriggerRequest, now: number): boolean {
    const windowStart = now - 60_000;
    const checks: Array<{ key: string; limit: number }> = [];
    if (req.source === "webhook") {
      checks.push({ key: `wh:${req.routineId}`, limit: WEBHOOK_RATE_LIMIT_PER_MIN });
    } else if (req.source === "email" || req.source === "channel") {
      checks.push({
        key: `sender:${req.source}:${req.routineId}:${req.senderId ?? "anon"}`,
        limit: SENDER_RATE_LIMIT_PER_MIN,
      });
      checks.push({
        key: `routine:${req.source}:${req.routineId}`,
        limit: WEBHOOK_RATE_LIMIT_PER_MIN,
      });
    }
    if (checks.length === 0) return true;
    const freshByKey = new Map<string, number[]>();
    for (const check of checks) {
      const entries = (this.rateBuckets.get(check.key) ?? []).filter((t) => t > windowStart);
      if (entries.length >= check.limit) {
        this.rateBuckets.set(check.key, entries);
        return false;
      }
      freshByKey.set(check.key, entries);
    }
    for (const [key, entries] of freshByKey) {
      entries.push(now);
      this.rateBuckets.delete(key);
      this.rateBuckets.set(key, entries);
    }
    if (this.rateBuckets.size > MAX_RATE_BUCKETS) {
      for (const [k, ts] of this.rateBuckets) {
        const fresh = ts.filter((t) => t > windowStart);
        if (fresh.length === 0) this.rateBuckets.delete(k);
        else this.rateBuckets.set(k, fresh);
      }
      while (this.rateBuckets.size > MAX_RATE_BUCKETS) {
        const oldest = this.rateBuckets.keys().next().value;
        if (oldest === undefined) break;
        this.rateBuckets.delete(oldest);
      }
    }
    return true;
  }

  private recordDedupKeysInMemory(keys: readonly string[], exp: number): void {
    for (const k of keys) {
      this.dedupSeen.delete(k);
      this.dedupSeen.set(k, exp);
    }
    while (this.dedupSeen.size > MAX_DEDUP_ENTRIES) {
      const oldest = this.dedupSeen.keys().next().value;
      if (oldest === undefined) break;
      this.dedupSeen.delete(oldest);
    }
  }

  private storeBlobBounded(sha: string, text: string): void {
    this.blobs.delete(sha);
    this.blobs.set(sha, text);
    while (this.blobs.size > MAX_BLOBS) {
      const oldest = this.blobs.keys().next().value;
      if (oldest === undefined) break;
      this.blobs.delete(oldest);
    }
  }

  private pruneExpiredDedup(now: number): void {
    for (const [k, exp] of this.dedupSeen) {
      if (exp <= now) this.dedupSeen.delete(k);
    }
    this.store?.pruneExpiredDedup(now);
  }

  private appendTickInMemory(tick: TriggerTickRecord): void {
    this.ticks.push(tick);
    if (this.ticks.length > MAX_TICKS) {
      this.ticks.splice(0, this.ticks.length - MAX_TICKS);
    }
  }

  private recordTick(
    routineId: string,
    tickId: string,
    at: number,
    result: TriggerTickResultKind,
    runId: string | null,
  ): void {
    const tick: TriggerTickRecord = { routineId, tickId, at, result, runId };
    this.store?.recordTick(tick);
    this.appendTickInMemory(tick);
  }
}

export function createTriggerPipelineForTest(
  opts: TriggerPipelineOptions = {},
  overrides: { disableDedup?: boolean } = {},
): TriggerPipeline {
  assertVitestOnly();
  const internal: InternalTriggerPipelineOptions = {
    ...opts,
    [INTERNAL_DISABLE_DEDUP]: overrides.disableDedup === true,
  };
  return new TriggerPipeline(internal);
}
