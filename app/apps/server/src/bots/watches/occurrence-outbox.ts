import { createHash, randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type OccurrenceRecord,
  type OccurrenceSource,
  type OccurrenceState,
  type OutboxDeliveryRecord,
  type OutboxDeliveryState,
  P45_WORKFLOW_LIMITS,
  type WatchCursorRecord,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInSavepointTx } from "../runtime/run-fsm";

const P45_OCCURRENCE_NAMESPACE_BYTES = Buffer.from("a74f9c2e81b450d39e2a7c410b6d5e91", "hex");

export function runInImmediateSavepoint<T>(db: DatabaseSync, _prefix: string, fn: () => T): T {
  return runInSavepointTx(db, fn);
}

export function computeOccurrenceId(input: {
  readonly botId: string;
  readonly routineId: string;
  readonly routineRev: number;
  readonly source: OccurrenceSource;
  readonly externalOccurrenceKey: string;
}): string {
  const canonical = JSON.stringify([
    input.botId,
    input.routineId,
    input.routineRev,
    input.source,
    input.externalOccurrenceKey,
  ]);
  return createHash("sha256").update(canonical, "utf8").digest("hex");
}

export function computeDeterministicRunId(occurrenceId: string): string {
  const digest = createHash("sha1")
    .update(P45_OCCURRENCE_NAMESPACE_BYTES)
    .update(occurrenceId, "utf8")
    .digest();
  const bytes = Buffer.from(digest.subarray(0, 16));
  const b6 = bytes[6] ?? 0;
  const b8 = bytes[8] ?? 0;
  bytes[6] = (b6 & 0x0f) | 0x50;
  bytes[8] = (b8 & 0x3f) | 0x80;
  const hex = bytes.toString("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

const OCCURRENCE_OUTBOX_TABLES = [
  "bot_occurrences",
  "bot_watch_cursors",
  "bot_outbox_deliveries",
  "bot_occurrence_ticks",
] as const;

export function ensureOccurrenceOutboxSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, OCCURRENCE_OUTBOX_TABLES, (database) => {
    database.exec(`
    CREATE TABLE IF NOT EXISTS bot_occurrences (
      occurrence_id TEXT PRIMARY KEY CHECK (length(occurrence_id) = 64 AND occurrence_id NOT GLOB '*[^0-9a-f]*'),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      routine_id TEXT NOT NULL CHECK (length(trim(routine_id)) > 0),
      routine_rev INTEGER NOT NULL CHECK (routine_rev >= 1),
      source TEXT NOT NULL CHECK (source IN ('schedule','webhook','mcp_event','email','channel','watch','manual')),
      external_key TEXT NOT NULL CHECK (length(external_key) > 0),
      taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
      authority_ceiling INTEGER NOT NULL CHECK (authority_ceiling BETWEEN 0 AND 3),
      run_id TEXT NOT NULL UNIQUE CHECK (length(run_id) = 36),
      state TEXT NOT NULL CHECK (state IN ('pending','claimed','completed','quiet_skip','failed')),
      payload_json TEXT NOT NULL CHECK (json_valid(payload_json)),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
      CHECK (source != 'watch' OR (taint = 1 AND authority_ceiling <= 1)),
      CHECK (taint = 0 OR authority_ceiling <= 1)
    );
    CREATE TABLE IF NOT EXISTS bot_watch_cursors (
      watch_id TEXT PRIMARY KEY CHECK (length(trim(watch_id)) > 0),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      routine_id TEXT NOT NULL CHECK (length(trim(routine_id)) > 0),
      baseline_recorded INTEGER NOT NULL CHECK (baseline_recorded IN (0, 1)),
      change_seq INTEGER NOT NULL DEFAULT 0 CHECK (change_seq >= 0),
      last_digest_sha256 TEXT CHECK (last_digest_sha256 IS NULL OR (length(last_digest_sha256) = 64 AND last_digest_sha256 NOT GLOB '*[^0-9a-f]*')),
      watermark_json TEXT NOT NULL CHECK (json_valid(watermark_json)),
      consecutive_errors INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_errors >= 0),
      needs_you_card_id TEXT,
      watch_disabled INTEGER NOT NULL DEFAULT 0 CHECK (watch_disabled IN (0, 1)),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
    );
    CREATE TABLE IF NOT EXISTS bot_outbox_deliveries (
      delivery_id TEXT PRIMARY KEY CHECK (length(trim(delivery_id)) > 0),
      occurrence_id TEXT NOT NULL UNIQUE REFERENCES bot_occurrences(occurrence_id),
      consumer_lease_owner TEXT,
      lease_until INTEGER CHECK (lease_until IS NULL OR lease_until >= 0),
      next_attempt_at INTEGER NOT NULL DEFAULT 0 CHECK (next_attempt_at >= 0),
      attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
      max_attempts INTEGER NOT NULL DEFAULT 5 CHECK (max_attempts >= 1),
      state TEXT NOT NULL CHECK (state IN ('pending','claimed','completed','failed')),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
    );
    CREATE TABLE IF NOT EXISTS bot_occurrence_ticks (
      tick_id TEXT PRIMARY KEY CHECK (length(trim(tick_id)) > 0),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      routine_id TEXT NOT NULL CHECK (length(trim(routine_id)) > 0),
      occurrence_id TEXT,
      result TEXT NOT NULL CHECK (result IN ('quiet_skip','run','error','deduped','baseline')),
      at INTEGER NOT NULL CHECK (at >= 0)
    );
  `);
  });
}

export interface WatchCursorUpdate {
  readonly watchId: string;
  readonly botId: string;
  readonly routineId: string;
  readonly baselineRecorded: boolean;
  readonly changeSeq: number;
  readonly lastDigestSha256: string | null;
  readonly watermark: Readonly<Record<string, string>>;
  readonly consecutiveErrors: number;
  readonly needsYouCardId: string | null;
  readonly watchDisabled?: boolean;
}

export interface WatchCursorWithDisabled extends WatchCursorRecord {
  readonly watchDisabled: boolean;
}

export interface EnqueueOccurrenceInput {
  readonly botId: string;
  readonly routineId: string;
  readonly routineRev: number;
  readonly source: OccurrenceSource;
  readonly externalOccurrenceKey: string;
  readonly taint: 0 | 1;
  readonly authorityCeiling: number;
  readonly payload: unknown;
  readonly nowMs: number;
  readonly maxAttempts?: number;
  readonly cursorUpdate?: WatchCursorUpdate;
}

export interface EnqueueOccurrenceResult {
  readonly occurrenceId: string;
  readonly runId: string;
  readonly deduplicated: boolean;
  readonly deliveryId: string;
}

export interface ClaimedOutboxItem {
  readonly delivery: OutboxDeliveryRecord;
  readonly occurrence: OccurrenceRecord;
}

interface RawOccurrenceRow {
  occurrence_id: string;
  bot_id: string;
  routine_id: string;
  routine_rev: number;
  source: OccurrenceSource;
  external_key: string;
  taint: 0 | 1;
  authority_ceiling: number;
  run_id: string;
  state: OccurrenceState;
  payload_json: string;
  created_at: number;
  updated_at: number;
}

interface RawDeliveryRow {
  delivery_id: string;
  occurrence_id: string;
  consumer_lease_owner: string | null;
  lease_until: number | null;
  next_attempt_at: number;
  attempts: number;
  max_attempts: number;
  state: OutboxDeliveryState;
  created_at: number;
  updated_at: number;
}

interface RawCursorRow {
  watch_id: string;
  bot_id: string;
  routine_id: string;
  baseline_recorded: number;
  change_seq: number;
  last_digest_sha256: string | null;
  watermark_json: string;
  consecutive_errors: number;
  needs_you_card_id: string | null;
  watch_disabled: number;
  updated_at: number;
}

function mapOccurrenceRow(row: RawOccurrenceRow): OccurrenceRecord {
  return {
    occurrenceId: row.occurrence_id,
    botId: row.bot_id,
    routineId: row.routine_id,
    routineRev: row.routine_rev,
    source: row.source,
    externalOccurrenceKey: row.external_key,
    taint: row.taint,
    authorityCeiling: row.authority_ceiling,
    runId: row.run_id,
    state: row.state,
    payloadJson: row.payload_json,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  };
}

function mapDeliveryRow(row: RawDeliveryRow): OutboxDeliveryRecord {
  return {
    deliveryId: row.delivery_id,
    occurrenceId: row.occurrence_id,
    consumerLeaseOwner: row.consumer_lease_owner,
    leaseUntil: row.lease_until,
    nextAttemptAt: row.next_attempt_at,
    attempts: row.attempts,
    maxAttempts: row.max_attempts,
    state: row.state,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  };
}

function parseSafeWatermarkObject(json: string): Record<string, string> {
  const raw = JSON.parse(json) as Record<string, unknown>;
  const safe = Object.create(null) as Record<string, string>;
  for (const [k, v] of Object.entries(raw)) {
    if (k === "__proto__" || k === "constructor" || k === "prototype") {
      continue;
    }
    if (typeof v === "string") {
      safe[k] = v;
    }
  }
  return safe;
}

export class OccurrenceOutbox {
  readonly db: DatabaseSync;

  constructor(db: DatabaseSync) {
    this.db = db;
    ensureOccurrenceOutboxSchema(db);
  }

  private upsertCursorInTx(cursor: WatchCursorUpdate, nowMs: number): void {
    const disabledVal = cursor.watchDisabled === true ? 1 : 0;
    const preserveExisting = cursor.watchDisabled === undefined;
    this.db
      .prepare(
        `INSERT INTO bot_watch_cursors (
          watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256,
          watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(watch_id) DO UPDATE SET
          baseline_recorded = excluded.baseline_recorded,
          change_seq = excluded.change_seq,
          last_digest_sha256 = excluded.last_digest_sha256,
          watermark_json = excluded.watermark_json,
          consecutive_errors = excluded.consecutive_errors,
          needs_you_card_id = excluded.needs_you_card_id,
          watch_disabled = ${preserveExisting ? "bot_watch_cursors.watch_disabled" : "excluded.watch_disabled"},
          updated_at = excluded.updated_at`,
      )
      .run(
        cursor.watchId,
        cursor.botId,
        cursor.routineId,
        cursor.baselineRecorded ? 1 : 0,
        cursor.changeSeq,
        cursor.lastDigestSha256,
        JSON.stringify(cursor.watermark),
        cursor.consecutiveErrors,
        cursor.needsYouCardId,
        disabledVal,
        nowMs,
      );
  }

  setWatchDisabled(watchId: string, disabled: boolean, nowMs: number): boolean {
    return runInImmediateSavepoint(this.db, "watch_disable", () => {
      const res = this.db
        .prepare(
          "UPDATE bot_watch_cursors SET watch_disabled = ?, updated_at = ? WHERE watch_id = ?",
        )
        .run(disabled ? 1 : 0, nowMs, watchId);
      return Number(res.changes) === 1;
    });
  }

  getWatchCursor(watchId: string): WatchCursorWithDisabled | null {
    const row = this.db
      .prepare(
        `SELECT watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256,
                watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at
         FROM bot_watch_cursors WHERE watch_id = ?`,
      )
      .get(watchId) as unknown as RawCursorRow | undefined;
    if (!row) {
      return null;
    }
    return {
      watchId: row.watch_id,
      botId: row.bot_id,
      routineId: row.routine_id,
      baselineRecorded: row.baseline_recorded === 1,
      changeSeq: row.change_seq,
      lastDigestSha256: row.last_digest_sha256,
      watermark: parseSafeWatermarkObject(row.watermark_json),
      consecutiveErrors: row.consecutive_errors,
      needsYouCardId: row.needs_you_card_id,
      watchDisabled: row.watch_disabled === 1,
      updatedAt: row.updated_at,
    };
  }

  recordWatchCursorOnly(
    cursor: WatchCursorUpdate,
    tickResult: "quiet_skip" | "error" | "baseline",
    nowMs: number,
  ): void {
    runInImmediateSavepoint(this.db, "watch_cursor", () => {
      this.upsertCursorInTx(cursor, nowMs);
      this.db
        .prepare(
          `INSERT INTO bot_occurrence_ticks (tick_id, bot_id, routine_id, occurrence_id, result, at)
           VALUES (?, ?, ?, NULL, ?, ?)`,
        )
        .run(`tick_${randomUUID()}`, cursor.botId, cursor.routineId, tickResult, nowMs);
    });
  }

  recordWatchErrorAtomic(input: {
    readonly watchId: string;
    readonly botId: string;
    readonly routineId: string;
    readonly errorThreshold: number;
    readonly nowMs: number;
  }): {
    readonly consecutiveErrors: number;
    readonly needsYouCardCreated: boolean;
    readonly needsYouCardId: string | null;
  } {
    return runInImmediateSavepoint(this.db, "watch_err", () => {
      const prior = this.getWatchCursor(input.watchId);
      const nextErrors = (prior?.consecutiveErrors ?? 0) + 1;
      let needsYouCardId = prior?.needsYouCardId ?? null;
      let needsYouCardCreated = false;
      if (nextErrors >= input.errorThreshold && needsYouCardId === null) {
        const digest = createHash("sha256")
          .update(`${input.watchId}:${input.nowMs}:${nextErrors}`, "utf8")
          .digest("hex");
        needsYouCardId = `watch_card_${digest.slice(0, 20)}`;
        needsYouCardCreated = true;
      }
      this.upsertCursorInTx(
        {
          watchId: input.watchId,
          botId: input.botId,
          routineId: input.routineId,
          baselineRecorded: prior?.baselineRecorded ?? false,
          changeSeq: prior?.changeSeq ?? 0,
          lastDigestSha256: prior?.lastDigestSha256 ?? null,
          watermark: prior?.watermark ?? Object.create(null),
          consecutiveErrors: nextErrors,
          needsYouCardId,
        },
        input.nowMs,
      );
      this.db
        .prepare(
          `INSERT INTO bot_occurrence_ticks (tick_id, bot_id, routine_id, occurrence_id, result, at)
           VALUES (?, ?, ?, NULL, 'error', ?)`,
        )
        .run(`tick_${randomUUID()}`, input.botId, input.routineId, input.nowMs);
      return {
        consecutiveErrors: nextErrors,
        needsYouCardCreated,
        needsYouCardId,
      };
    });
  }

  enqueueOccurrenceAtomic(input: EnqueueOccurrenceInput): EnqueueOccurrenceResult {
    const effectiveTaint: 0 | 1 = input.source === "watch" ? 1 : input.taint;
    const effectiveCeiling =
      effectiveTaint === 1 ? Math.min(input.authorityCeiling, 1) : input.authorityCeiling;
    const maxAttempts = Math.min(
      Math.max(1, input.maxAttempts ?? P45_WORKFLOW_LIMITS.maxOutboxAttempts),
      20,
    );
    const occurrenceId = computeOccurrenceId({
      botId: input.botId,
      routineId: input.routineId,
      routineRev: input.routineRev,
      source: input.source,
      externalOccurrenceKey: input.externalOccurrenceKey,
    });
    const runId = computeDeterministicRunId(occurrenceId);
    const payloadJson = JSON.stringify(input.payload ?? {});

    return runInImmediateSavepoint(this.db, "outbox_enq", () => {
      const existing = this.db
        .prepare(
          `SELECT o.run_id AS run_id, d.delivery_id AS delivery_id
           FROM bot_occurrences o
           JOIN bot_outbox_deliveries d ON d.occurrence_id = o.occurrence_id
           WHERE o.occurrence_id = ?`,
        )
        .get(occurrenceId) as unknown as { run_id: string; delivery_id: string } | undefined;

      if (existing) {
        if (input.cursorUpdate) {
          this.upsertCursorInTx(input.cursorUpdate, input.nowMs);
        }
        this.db
          .prepare(
            `INSERT INTO bot_occurrence_ticks (tick_id, bot_id, routine_id, occurrence_id, result, at)
             VALUES (?, ?, ?, ?, 'deduped', ?)`,
          )
          .run(`tick_${randomUUID()}`, input.botId, input.routineId, occurrenceId, input.nowMs);
        return {
          occurrenceId,
          runId: existing.run_id,
          deduplicated: true,
          deliveryId: existing.delivery_id,
        };
      }

      const deliveryId = `del_${occurrenceId.slice(0, 24)}`;
      this.db
        .prepare(
          `INSERT INTO bot_occurrences (
            occurrence_id, bot_id, routine_id, routine_rev, source, external_key,
            taint, authority_ceiling, run_id, state, payload_json, created_at, updated_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?, ?)`,
        )
        .run(
          occurrenceId,
          input.botId,
          input.routineId,
          input.routineRev,
          input.source,
          input.externalOccurrenceKey,
          effectiveTaint,
          effectiveCeiling,
          runId,
          payloadJson,
          input.nowMs,
          input.nowMs,
        );

      this.db
        .prepare(
          `INSERT INTO bot_outbox_deliveries (
            delivery_id, occurrence_id, consumer_lease_owner, lease_until,
            next_attempt_at, attempts, max_attempts, state, created_at, updated_at
          ) VALUES (?, ?, NULL, NULL, ?, 0, ?, 'pending', ?, ?)`,
        )
        .run(deliveryId, occurrenceId, input.nowMs, maxAttempts, input.nowMs, input.nowMs);

      if (input.cursorUpdate) {
        this.upsertCursorInTx(input.cursorUpdate, input.nowMs);
      }

      this.db
        .prepare(
          `INSERT INTO bot_occurrence_ticks (tick_id, bot_id, routine_id, occurrence_id, result, at)
           VALUES (?, ?, ?, ?, 'run', ?)`,
        )
        .run(`tick_${randomUUID()}`, input.botId, input.routineId, occurrenceId, input.nowMs);

      return {
        occurrenceId,
        runId,
        deduplicated: false,
        deliveryId,
      };
    });
  }

  claimNextDue(input: {
    readonly consumerId: string;
    readonly nowMs: number;
    readonly leaseMs?: number;
  }): ClaimedOutboxItem | null {
    const leaseMs = Math.min(
      Math.max(1, input.leaseMs ?? 30_000),
      P45_WORKFLOW_LIMITS.maxOutboxLeaseMs,
    );
    const leaseUntil = input.nowMs + leaseMs;

    return runInImmediateSavepoint(this.db, "outbox_claim", () => {
      const exhausted = this.db
        .prepare(
          `SELECT delivery_id, occurrence_id FROM bot_outbox_deliveries
           WHERE state = 'claimed' AND lease_until <= ? AND attempts >= max_attempts`,
        )
        .all(input.nowMs) as unknown as Array<{ delivery_id: string; occurrence_id: string }>;

      for (const row of exhausted) {
        this.db
          .prepare(
            `UPDATE bot_outbox_deliveries
             SET state = 'failed', consumer_lease_owner = NULL, lease_until = NULL, updated_at = ?
             WHERE delivery_id = ?`,
          )
          .run(input.nowMs, row.delivery_id);
        this.db
          .prepare(
            `UPDATE bot_occurrences SET state = 'failed', updated_at = ? WHERE occurrence_id = ?`,
          )
          .run(input.nowMs, row.occurrence_id);
      }

      const candidate = this.db
        .prepare(
          `SELECT delivery_id, occurrence_id
           FROM bot_outbox_deliveries
           WHERE attempts < max_attempts
             AND ((state = 'pending' AND next_attempt_at <= ?) OR (state = 'claimed' AND lease_until <= ?))
           ORDER BY created_at ASC, delivery_id ASC
           LIMIT 1`,
        )
        .get(input.nowMs, input.nowMs) as unknown as
        | { delivery_id: string; occurrence_id: string }
        | undefined;

      if (!candidate) {
        return null;
      }

      const updateResult = this.db
        .prepare(
          `UPDATE bot_outbox_deliveries
           SET state = 'claimed',
               consumer_lease_owner = ?,
               lease_until = ?,
               attempts = attempts + 1,
               updated_at = ?
           WHERE delivery_id = ?
             AND attempts < max_attempts
             AND ((state = 'pending' AND next_attempt_at <= ?) OR (state = 'claimed' AND lease_until <= ?))`,
        )
        .run(
          input.consumerId,
          leaseUntil,
          input.nowMs,
          candidate.delivery_id,
          input.nowMs,
          input.nowMs,
        );

      if (updateResult.changes !== 1) {
        return null;
      }

      this.db
        .prepare(
          `UPDATE bot_occurrences
           SET state = 'claimed', updated_at = ?
           WHERE occurrence_id = ?`,
        )
        .run(input.nowMs, candidate.occurrence_id);

      const deliveryRow = this.db
        .prepare(
          `SELECT delivery_id, occurrence_id, consumer_lease_owner, lease_until,
                  next_attempt_at, attempts, max_attempts, state, created_at, updated_at
           FROM bot_outbox_deliveries WHERE delivery_id = ?`,
        )
        .get(candidate.delivery_id) as unknown as RawDeliveryRow | undefined;

      const occurrenceRow = this.db
        .prepare(
          `SELECT occurrence_id, bot_id, routine_id, routine_rev, source, external_key,
                  taint, authority_ceiling, run_id, state, payload_json, created_at, updated_at
           FROM bot_occurrences WHERE occurrence_id = ?`,
        )
        .get(candidate.occurrence_id) as unknown as RawOccurrenceRow | undefined;

      if (!deliveryRow || !occurrenceRow) {
        return null;
      }

      return {
        delivery: mapDeliveryRow(deliveryRow),
        occurrence: mapOccurrenceRow(occurrenceRow),
      };
    });
  }

  completeDelivery(input: {
    readonly deliveryId: string;
    readonly consumerId: string;
    readonly nowMs: number;
  }): boolean {
    return runInImmediateSavepoint(this.db, "outbox_done", () => {
      const row = this.db
        .prepare(
          `SELECT occurrence_id FROM bot_outbox_deliveries
           WHERE delivery_id = ? AND state = 'claimed' AND consumer_lease_owner = ?`,
        )
        .get(input.deliveryId, input.consumerId) as unknown as
        | { occurrence_id: string }
        | undefined;
      if (!row) {
        return false;
      }
      const res = this.db
        .prepare(
          `UPDATE bot_outbox_deliveries
           SET state = 'completed', lease_until = NULL, updated_at = ?
           WHERE delivery_id = ? AND state = 'claimed' AND consumer_lease_owner = ?`,
        )
        .run(input.nowMs, input.deliveryId, input.consumerId);
      if (res.changes !== 1) {
        return false;
      }
      this.db
        .prepare(
          `UPDATE bot_occurrences SET state = 'completed', updated_at = ? WHERE occurrence_id = ?`,
        )
        .run(input.nowMs, row.occurrence_id);
      return true;
    });
  }

  failDelivery(input: {
    readonly deliveryId: string;
    readonly consumerId: string;
    readonly nowMs: number;
    readonly retryable: boolean;
    readonly backoffBaseMs?: number;
  }): boolean {
    return runInImmediateSavepoint(this.db, "outbox_fail", () => {
      const row = this.db
        .prepare(
          `SELECT occurrence_id, attempts, max_attempts FROM bot_outbox_deliveries
           WHERE delivery_id = ? AND state = 'claimed' AND consumer_lease_owner = ?`,
        )
        .get(input.deliveryId, input.consumerId) as unknown as
        | { occurrence_id: string; attempts: number; max_attempts: number }
        | undefined;
      if (!row) {
        return false;
      }
      const canRetry = input.retryable && row.attempts < row.max_attempts;
      const nextDeliveryState: OutboxDeliveryState = canRetry ? "pending" : "failed";
      const nextOccurrenceState: OccurrenceState = canRetry ? "pending" : "failed";
      const baseMs = Math.max(100, input.backoffBaseMs ?? 1_000);
      const backoffMs = Math.min(300_000, baseMs * 2 ** Math.min(row.attempts, 10));
      const nextAttemptAt = canRetry ? input.nowMs + backoffMs : input.nowMs;
      const res = this.db
        .prepare(
          `UPDATE bot_outbox_deliveries
           SET state = ?, consumer_lease_owner = NULL, lease_until = NULL, next_attempt_at = ?, updated_at = ?
           WHERE delivery_id = ? AND state = 'claimed' AND consumer_lease_owner = ?`,
        )
        .run(nextDeliveryState, nextAttemptAt, input.nowMs, input.deliveryId, input.consumerId);
      if (res.changes !== 1) {
        return false;
      }
      this.db
        .prepare(`UPDATE bot_occurrences SET state = ?, updated_at = ? WHERE occurrence_id = ?`)
        .run(nextOccurrenceState, input.nowMs, row.occurrence_id);
      return true;
    });
  }

  countOccurrences(botId?: string): number {
    if (botId) {
      const row = this.db
        .prepare("SELECT COUNT(*) AS cnt FROM bot_occurrences WHERE bot_id = ?")
        .get(botId) as unknown as { cnt: number };
      return row.cnt;
    }
    const row = this.db.prepare("SELECT COUNT(*) AS cnt FROM bot_occurrences").get() as unknown as {
      cnt: number;
    };
    return row.cnt;
  }

  listTicks(routineId: string): Array<{ result: string; at: number; occurrenceId: string | null }> {
    const rows = this.db
      .prepare(
        `SELECT result, at, occurrence_id FROM bot_occurrence_ticks
         WHERE routine_id = ? ORDER BY at ASC, tick_id ASC`,
      )
      .all(routineId) as unknown as Array<{
      result: string;
      at: number;
      occurrence_id: string | null;
    }>;
    return rows.map((row) => ({
      result: row.result,
      at: row.at,
      occurrenceId: row.occurrence_id,
    }));
  }

  closeInactiveDeliveryWithoutRetry(input: {
    readonly deliveryId: string;
    readonly consumerId: string;
    readonly nowMs: number;
  }): boolean {
    return this.failDelivery({
      deliveryId: input.deliveryId,
      consumerId: input.consumerId,
      nowMs: input.nowMs,
      retryable: false,
    });
  }
}

export function isRoutineActiveForOutboxDispatch(
  db: DatabaseSync,
  botId: string,
  routineId: string,
): boolean {
  const hasTable = (name: string): boolean =>
    Boolean(
      db.prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?").get(name),
    );

  const hasColumn = (table: string, column: string): boolean => {
    const cols = db.prepare(`PRAGMA table_info(${table})`).all() as Array<{ name?: string }>;
    return cols.some((col) => col.name === column);
  };

  if (hasTable("bots")) {
    const botRow = db.prepare("SELECT state FROM bots WHERE bot_id = ?").get(botId) as
      | { state?: string }
      | undefined;
    if (botRow?.state !== "active") {
      return false;
    }
  }

  let foundRoutineRecord = false;

  if (hasTable("trigger_routine_state")) {
    const hasBotIdCol = hasColumn("trigger_routine_state", "bot_id");
    let triggerRow: { state?: string } | undefined;
    if (hasBotIdCol) {
      triggerRow = db
        .prepare(
          "SELECT state FROM trigger_routine_state WHERE bot_id = ? AND routine_id = ? LIMIT 1",
        )
        .get(botId, routineId) as { state?: string } | undefined;
      if (!triggerRow) {
        const legacyRow = db
          .prepare(
            "SELECT state FROM trigger_routine_state WHERE routine_id = ? AND bot_id IS NULL LIMIT 1",
          )
          .get(routineId) as { state?: string } | undefined;
        if (legacyRow) {
          const ownedByOther =
            (hasTable("bot_routines") &&
              Boolean(
                db
                  .prepare(
                    "SELECT 1 FROM bot_routines WHERE routine_id = ? AND bot_id != ? LIMIT 1",
                  )
                  .get(routineId, botId),
              )) ||
            (hasTable("bot_watch_cursors") &&
              Boolean(
                db
                  .prepare(
                    "SELECT 1 FROM bot_watch_cursors WHERE routine_id = ? AND bot_id != ? LIMIT 1",
                  )
                  .get(routineId, botId),
              ));
          const ownedByBot =
            !ownedByOther &&
            (routineId.startsWith(`${botId}:`) ||
              (hasTable("bot_routines") &&
                Boolean(
                  db
                    .prepare(
                      "SELECT 1 FROM bot_routines WHERE routine_id = ? AND bot_id = ? LIMIT 1",
                    )
                    .get(routineId, botId),
                )) ||
              (hasTable("bot_watch_cursors") &&
                Boolean(
                  db
                    .prepare(
                      "SELECT 1 FROM bot_watch_cursors WHERE routine_id = ? AND bot_id = ? LIMIT 1",
                    )
                    .get(routineId, botId),
                )));
          if (ownedByBot) {
            triggerRow = legacyRow;
          }
        }
      }
    } else {
      triggerRow = db
        .prepare("SELECT state FROM trigger_routine_state WHERE routine_id = ?")
        .get(routineId) as { state?: string } | undefined;
    }
    if (triggerRow) {
      foundRoutineRecord = true;
      if (triggerRow.state !== "enabled") {
        return false;
      }
    }
  }

  if (hasTable("bot_watch_cursors")) {
    const watchRow = db
      .prepare(
        "SELECT watch_disabled FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ? LIMIT 1",
      )
      .get(botId, routineId) as { watch_disabled?: number } | undefined;
    if (watchRow) {
      foundRoutineRecord = true;
      if (watchRow.watch_disabled === 1) {
        return false;
      }
    }
  }

  if (hasTable("bot_routines")) {
    const routineRow = db
      .prepare(
        "SELECT state, watch_disabled FROM bot_routines WHERE bot_id = ? AND routine_id = ? LIMIT 1",
      )
      .get(botId, routineId) as { state?: string; watch_disabled?: number } | undefined;
    if (routineRow) {
      foundRoutineRecord = true;
      if (routineRow.state !== "active" || routineRow.watch_disabled === 1) {
        return false;
      }
    }
  }

  return foundRoutineRecord;
}
