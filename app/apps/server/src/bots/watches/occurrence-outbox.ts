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
} from "../../../../../packages/contracts/src/p45-workflows.js";

const P45_OCCURRENCE_NAMESPACE_BYTES = Buffer.from("6ba7b8109dad11d180b400c04fd430c8", "hex");

let outboxSavepointSeq = 0;

export const OUTBOX_TEST_FAULT_SYMBOL: unique symbol = Symbol("p45.outbox.testFault");

export interface OutboxTestFaultConfig {
  crashBeforeCommit?: boolean;
}

const vitestOutboxFaults = new WeakMap<OccurrenceOutbox, OutboxTestFaultConfig>();

export function setOutboxTestFaultForVitest(
  outbox: OccurrenceOutbox,
  fault: OutboxTestFaultConfig | null,
): void {
  if (process.env.VITEST !== "true") {
    throw new Error("test_fault_forbidden_outside_vitest");
  }
  if (fault === null) {
    vitestOutboxFaults.delete(outbox);
    return;
  }
  vitestOutboxFaults.set(outbox, fault);
}

function getOutboxFault(outbox: OccurrenceOutbox): OutboxTestFaultConfig | undefined {
  if (process.env.VITEST !== "true") {
    return undefined;
  }
  return vitestOutboxFaults.get(outbox);
}

export function runInImmediateSavepoint<T>(db: DatabaseSync, prefix: string, fn: () => T): T {
  outboxSavepointSeq += 1;
  const sp = `p45_${prefix}_${outboxSavepointSeq}`;
  const startedImmediate = !db.isTransaction;
  if (startedImmediate) {
    db.exec("BEGIN IMMEDIATE");
  }
  db.exec(`SAVEPOINT ${sp}`);
  try {
    const result = fn();
    db.exec(`RELEASE SAVEPOINT ${sp}`);
    if (startedImmediate) {
      db.exec("COMMIT");
    }
    return result;
  } catch (error) {
    try {
      db.exec(`ROLLBACK TO SAVEPOINT ${sp}`);
      db.exec(`RELEASE SAVEPOINT ${sp}`);
    } catch {}
    if (startedImmediate && db.isTransaction) {
      try {
        db.exec("ROLLBACK");
      } catch {}
    }
    throw error;
  }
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

export function ensureOccurrenceOutboxSchema(db: DatabaseSync): void {
  db.exec(`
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
      last_digest_sha256 TEXT CHECK (last_digest_sha256 IS NULL OR (length(last_digest_sha256) = 64 AND last_digest_sha256 NOT GLOB '*[^0-9a-f]*')),
      watermark_json TEXT NOT NULL CHECK (json_valid(watermark_json)),
      consecutive_errors INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_errors >= 0),
      needs_you_card_id TEXT,
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
    );
    CREATE TABLE IF NOT EXISTS bot_outbox_deliveries (
      delivery_id TEXT PRIMARY KEY CHECK (length(trim(delivery_id)) > 0),
      occurrence_id TEXT NOT NULL UNIQUE REFERENCES bot_occurrences(occurrence_id),
      consumer_lease_owner TEXT,
      lease_until INTEGER CHECK (lease_until IS NULL OR lease_until >= 0),
      attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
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
}

export interface WatchCursorUpdate {
  readonly watchId: string;
  readonly botId: string;
  readonly routineId: string;
  readonly baselineRecorded: boolean;
  readonly lastDigestSha256: string | null;
  readonly watermark: Readonly<Record<string, string>>;
  readonly consecutiveErrors: number;
  readonly needsYouCardId: string | null;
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
  attempts: number;
  state: OutboxDeliveryState;
  created_at: number;
  updated_at: number;
}

interface RawCursorRow {
  watch_id: string;
  bot_id: string;
  routine_id: string;
  baseline_recorded: number;
  last_digest_sha256: string | null;
  watermark_json: string;
  consecutive_errors: number;
  needs_you_card_id: string | null;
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
    attempts: row.attempts,
    state: row.state,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  };
}

export class OccurrenceOutbox {
  readonly [OUTBOX_TEST_FAULT_SYMBOL] = true;
  private readonly db: DatabaseSync;

  constructor(db: DatabaseSync) {
    this.db = db;
    ensureOccurrenceOutboxSchema(db);
  }

  private upsertCursorInTx(cursor: WatchCursorUpdate, nowMs: number): void {
    this.db
      .prepare(
        `INSERT INTO bot_watch_cursors (
          watch_id, bot_id, routine_id, baseline_recorded, last_digest_sha256,
          watermark_json, consecutive_errors, needs_you_card_id, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(watch_id) DO UPDATE SET
          baseline_recorded = excluded.baseline_recorded,
          last_digest_sha256 = excluded.last_digest_sha256,
          watermark_json = excluded.watermark_json,
          consecutive_errors = excluded.consecutive_errors,
          needs_you_card_id = excluded.needs_you_card_id,
          updated_at = excluded.updated_at`,
      )
      .run(
        cursor.watchId,
        cursor.botId,
        cursor.routineId,
        cursor.baselineRecorded ? 1 : 0,
        cursor.lastDigestSha256,
        JSON.stringify(cursor.watermark),
        cursor.consecutiveErrors,
        cursor.needsYouCardId,
        nowMs,
      );
  }

  getWatchCursor(watchId: string): WatchCursorRecord | null {
    const row = this.db
      .prepare(
        `SELECT watch_id, bot_id, routine_id, baseline_recorded, last_digest_sha256,
                watermark_json, consecutive_errors, needs_you_card_id, updated_at
         FROM bot_watch_cursors WHERE watch_id = ?`,
      )
      .get(watchId) as RawCursorRow | undefined;
    if (!row) {
      return null;
    }
    const parsedWatermark = JSON.parse(row.watermark_json) as Record<string, string>;
    return {
      watchId: row.watch_id,
      botId: row.bot_id,
      routineId: row.routine_id,
      baselineRecorded: row.baseline_recorded === 1,
      lastDigestSha256: row.last_digest_sha256,
      watermark: parsedWatermark,
      consecutiveErrors: row.consecutive_errors,
      needsYouCardId: row.needs_you_card_id,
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

  enqueueOccurrenceAtomic(input: EnqueueOccurrenceInput): EnqueueOccurrenceResult {
    const effectiveTaint: 0 | 1 = input.source === "watch" ? 1 : input.taint;
    const effectiveCeiling =
      effectiveTaint === 1 ? Math.min(input.authorityCeiling, 1) : input.authorityCeiling;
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
        .get(occurrenceId) as { run_id: string; delivery_id: string } | undefined;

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
            attempts, state, created_at, updated_at
          ) VALUES (?, ?, NULL, NULL, 0, 'pending', ?, ?)`,
        )
        .run(deliveryId, occurrenceId, input.nowMs, input.nowMs);

      const fault = getOutboxFault(this);
      if (fault?.crashBeforeCommit) {
        fault.crashBeforeCommit = false;
        throw new Error("E_SIMULATED_PRE_CURSOR_CRASH");
      }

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
      const candidate = this.db
        .prepare(
          `SELECT delivery_id, occurrence_id
           FROM bot_outbox_deliveries
           WHERE state = 'pending' OR (state = 'claimed' AND lease_until <= ?)
           ORDER BY created_at ASC, delivery_id ASC
           LIMIT 1`,
        )
        .get(input.nowMs) as { delivery_id: string; occurrence_id: string } | undefined;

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
             AND (state = 'pending' OR (state = 'claimed' AND lease_until <= ?))`,
        )
        .run(input.consumerId, leaseUntil, input.nowMs, candidate.delivery_id, input.nowMs);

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
                  attempts, state, created_at, updated_at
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
        .get(input.deliveryId, input.consumerId) as { occurrence_id: string } | undefined;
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
  }): boolean {
    return runInImmediateSavepoint(this.db, "outbox_fail", () => {
      const row = this.db
        .prepare(
          `SELECT occurrence_id FROM bot_outbox_deliveries
           WHERE delivery_id = ? AND state = 'claimed' AND consumer_lease_owner = ?`,
        )
        .get(input.deliveryId, input.consumerId) as { occurrence_id: string } | undefined;
      if (!row) {
        return false;
      }
      const nextDeliveryState: OutboxDeliveryState = input.retryable ? "pending" : "failed";
      const nextOccurrenceState: OccurrenceState = input.retryable ? "pending" : "failed";
      const res = this.db
        .prepare(
          `UPDATE bot_outbox_deliveries
           SET state = ?, consumer_lease_owner = NULL, lease_until = NULL, updated_at = ?
           WHERE delivery_id = ? AND state = 'claimed' AND consumer_lease_owner = ?`,
        )
        .run(nextDeliveryState, input.nowMs, input.deliveryId, input.consumerId);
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
        .get(botId) as { cnt: number };
      return row.cnt;
    }
    const row = this.db.prepare("SELECT COUNT(*) AS cnt FROM bot_occurrences").get() as {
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
      .all(routineId) as Array<{ result: string; at: number; occurrence_id: string | null }>;
    return rows.map((row) => ({
      result: row.result,
      at: row.at,
      occurrenceId: row.occurrence_id,
    }));
  }
}
