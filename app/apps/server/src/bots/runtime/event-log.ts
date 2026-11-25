import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

export const MAX_BOT_RUN_EVENT_PAYLOAD_BYTES = 8192;
export const GENESIS_EVENT_SHA256 = "0".repeat(64);

export interface BotRunEventRecord {
  readonly runId: string;
  readonly seq: number;
  readonly type: string;
  readonly payloadJson: string;
  readonly prevSha256: string;
  readonly sha256: string;
  readonly at: number;
}

export interface EventChainAnchor {
  readonly expectedSeq: number;
  readonly expectedHeadSha256: string;
}

export interface EventChainVerificationResult {
  readonly valid: boolean;
  readonly count: number;
  readonly headSha256: string;
  readonly brokenAtSeq?: number;
  readonly reason?: string;
}

export class EventPayloadTooLargeError extends Error {
  readonly actualBytes: number;
  readonly maxBytes: number;

  constructor(actualBytes: number, maxBytes = MAX_BOT_RUN_EVENT_PAYLOAD_BYTES) {
    super(
      `Event payload size ${actualBytes} bytes exceeds limit ${maxBytes} bytes; spill large data to output_ref`,
    );
    this.name = "EventPayloadTooLargeError";
    this.actualBytes = actualBytes;
    this.maxBytes = maxBytes;
  }
}

export function computeBotRunEventSha256(
  prevSha256: string,
  seq: number,
  type: string,
  payloadJson: string,
  at: number,
): string {
  const canonical = JSON.stringify([prevSha256, seq, type, payloadJson, at]);
  return createHash("sha256").update(canonical, "utf8").digest("hex");
}

interface RawEventRow {
  readonly run_id: string;
  readonly seq: number;
  readonly type: string;
  readonly payload_json: string;
  readonly prev_sha256: string;
  readonly sha256: string;
  readonly at: number;
}

interface HeadRow {
  readonly seq: number;
  readonly sha256: string;
}

export function ensureBotRunEventsSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, ["bot_run_events"], (database) => {
    database.exec(`
      CREATE TABLE IF NOT EXISTS bot_run_events (
        run_id TEXT NOT NULL CHECK (length(trim(run_id)) > 0),
        seq INTEGER NOT NULL CHECK (seq >= 1),
        type TEXT NOT NULL CHECK (length(trim(type)) > 0),
        payload_json TEXT NOT NULL CHECK (length(CAST(payload_json AS BLOB)) <= 8192),
        prev_sha256 TEXT NOT NULL,
        sha256 TEXT NOT NULL,
        at INTEGER NOT NULL CHECK (at >= 0),
        PRIMARY KEY (run_id, seq)
      );
    `);
  });
}

export class BotRunEventLog {
  private readonly db: DatabaseSync;
  private readonly now: () => number;

  constructor(
    db: DatabaseSync,
    opts: { readonly now?: () => number; readonly skipSchemaInit?: boolean } = {},
  ) {
    this.db = db;
    this.now = opts.now ?? Date.now;
    if (!opts.skipSchemaInit) {
      ensureBotRunEventsSchema(this.db);
    }
  }

  append(runId: string, type: string, payload: unknown, atOverride?: number): BotRunEventRecord {
    const cleanRunId = runId.trim();
    const cleanType = type.trim();
    if (cleanRunId.length === 0) {
      throw new Error("Event runId must be non-empty");
    }
    if (cleanType.length === 0) {
      throw new Error("Event type must be non-empty");
    }
    const payloadJson = JSON.stringify(payload ?? {});
    const byteLength = Buffer.byteLength(payloadJson, "utf8");
    if (byteLength > MAX_BOT_RUN_EVENT_PAYLOAD_BYTES) {
      throw new EventPayloadTooLargeError(byteLength, MAX_BOT_RUN_EVENT_PAYLOAD_BYTES);
    }
    const at = atOverride ?? this.now();
    if (!Number.isInteger(at) || at < 0) {
      throw new Error("Event timestamp must be a non-negative integer");
    }

    const head = this.db
      .prepare("SELECT seq, sha256 FROM bot_run_events WHERE run_id = ? ORDER BY seq DESC LIMIT 1")
      .get(cleanRunId) as HeadRow | undefined;

    const seq = head ? head.seq + 1 : 1;
    const prevSha256 = head ? head.sha256 : GENESIS_EVENT_SHA256;
    const sha256 = computeBotRunEventSha256(prevSha256, seq, cleanType, payloadJson, at);

    this.db
      .prepare(
        "INSERT INTO bot_run_events (run_id, seq, type, payload_json, prev_sha256, sha256, at) VALUES (?, ?, ?, ?, ?, ?, ?)",
      )
      .run(cleanRunId, seq, cleanType, payloadJson, prevSha256, sha256, at);

    return Object.freeze({
      runId: cleanRunId,
      seq,
      type: cleanType,
      payloadJson,
      prevSha256,
      sha256,
      at,
    });
  }

  list(runId: string): readonly BotRunEventRecord[] {
    const rows = this.db
      .prepare(
        "SELECT run_id, seq, type, payload_json, prev_sha256, sha256, at FROM bot_run_events WHERE run_id = ? ORDER BY seq ASC",
      )
      .all(runId) as unknown as RawEventRow[];

    return Object.freeze(
      rows.map((row) =>
        Object.freeze({
          runId: row.run_id,
          seq: row.seq,
          type: row.type,
          payloadJson: row.payload_json,
          prevSha256: row.prev_sha256,
          sha256: row.sha256,
          at: row.at,
        }),
      ),
    );
  }

  verifyChain(runId: string, anchor?: EventChainAnchor): EventChainVerificationResult {
    const events = this.list(runId);
    let expectedPrev = GENESIS_EVENT_SHA256;
    let expectedSeq = 1;

    for (const ev of events) {
      if (ev.seq !== expectedSeq) {
        return {
          valid: false,
          count: events.length,
          headSha256: expectedPrev,
          brokenAtSeq: ev.seq,
          reason: `Expected sequence ${expectedSeq}, found ${ev.seq}`,
        };
      }
      if (Buffer.byteLength(ev.payloadJson, "utf8") > MAX_BOT_RUN_EVENT_PAYLOAD_BYTES) {
        return {
          valid: false,
          count: events.length,
          headSha256: expectedPrev,
          brokenAtSeq: ev.seq,
          reason: "Event payload exceeds 8192 byte cap",
        };
      }
      if (ev.prevSha256 !== expectedPrev) {
        return {
          valid: false,
          count: events.length,
          headSha256: expectedPrev,
          brokenAtSeq: ev.seq,
          reason: `prev_sha256 mismatch at seq ${ev.seq}`,
        };
      }
      const recomputed = computeBotRunEventSha256(
        ev.prevSha256,
        ev.seq,
        ev.type,
        ev.payloadJson,
        ev.at,
      );
      if (recomputed !== ev.sha256) {
        return {
          valid: false,
          count: events.length,
          headSha256: expectedPrev,
          brokenAtSeq: ev.seq,
          reason: `sha256 digest mismatch at seq ${ev.seq}`,
        };
      }
      expectedPrev = ev.sha256;
      expectedSeq += 1;
    }

    if (anchor) {
      if (events.length !== anchor.expectedSeq) {
        return {
          valid: false,
          count: events.length,
          headSha256: expectedPrev,
          brokenAtSeq: events.length + 1,
          reason: `Tail truncation or extra events: expected ${anchor.expectedSeq}, found ${events.length}`,
        };
      }
      if (expectedPrev !== anchor.expectedHeadSha256) {
        return {
          valid: false,
          count: events.length,
          headSha256: expectedPrev,
          brokenAtSeq: events.length,
          reason: "Event chain head digest does not match external anchor",
        };
      }
    }

    return {
      valid: true,
      count: events.length,
      headSha256: expectedPrev,
    };
  }
}
