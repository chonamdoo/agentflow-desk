import { createHash, randomBytes } from "node:crypto";
import {
  closeSync,
  fsyncSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  writeSync,
} from "node:fs";
import { basename, join, resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { gunzipSync, gzipSync } from "node:zlib";
import { computeBotRunEventSha256, GENESIS_EVENT_SHA256 } from "../runtime/event-log";
import { runInImmediateTx } from "./bot-validation";
import { readActiveVitestFaults } from "./vitest-fault-harness";

export const BOT_EVENTS_ARCHIVE_SCHEMA = "agentflow.bot_events_archive.v1" as const;
export const DEFAULT_BOT_EVENTS_RETENTION_DAYS = 30;
export const DEFAULT_BOT_EVENTS_MAX_ROWS = 100_000;
export const MS_PER_DAY = 86_400_000;

export const TERMINAL_BOT_RUN_STATES: ReadonlySet<string> = new Set([
  "QUIET_SKIP",
  "DONE",
  "FAILED",
  "CANCELLED",
  "ESTOPPED",
]);

export type BotEventsRetentionErrorCode =
  | "invalid_retention_policy"
  | "schema_missing"
  | "archive_write_failed"
  | "archive_verification_failed"
  | "concurrent_event_mutation";

export class BotEventsRetentionError extends Error {
  readonly code: BotEventsRetentionErrorCode;

  constructor(code: BotEventsRetentionErrorCode, message: string) {
    super(message);
    this.name = "BotEventsRetentionError";
    this.code = code;
  }
}

export interface BotEventsRetentionOptions {
  readonly retentionDays?: number;
  readonly maxRows?: number;
  readonly archiveDir: string;
  readonly compress?: boolean;
  readonly nowMs?: () => number;
}

export interface BotEventArchiveRunChainSummary {
  readonly runId: string;
  readonly eventCount: number;
  readonly firstSeq: number;
  readonly lastSeq: number;
  readonly headSha256: string;
}

export interface BotEventsArchiveManifest {
  readonly schema: typeof BOT_EVENTS_ARCHIVE_SCHEMA;
  readonly createdAt: string;
  readonly createdAtMs: number;
  readonly archiveFile: string;
  readonly compression: "gzip" | "none";
  readonly archiveSha256: string;
  readonly archiveBytes: number;
  readonly ndjsonSha256: string;
  readonly ndjsonBytes: number;
  readonly rowCount: number;
  readonly runIds: readonly string[];
  readonly minEventAt: number;
  readonly maxEventAt: number;
  readonly policy: {
    readonly retentionDays: number;
    readonly maxRows: number;
  };
  readonly runChains: readonly BotEventArchiveRunChainSummary[];
}

export interface BotEventsRetentionResult {
  readonly archivedRows: number;
  readonly deletedRows: number;
  readonly remainingRows: number;
  readonly archivedRunIds: readonly string[];
  readonly archivePath: string | null;
  readonly manifestPath: string | null;
  readonly manifest: BotEventsArchiveManifest | null;
  readonly preserved: {
    readonly activeRunIds: readonly string[];
    readonly unsealedDeliverableRunIds: readonly string[];
    readonly estopProtectedRunIds: readonly string[];
  };
}

export interface VerifyBotEventsArchiveResult {
  readonly valid: boolean;
  readonly reason?: string;
  readonly manifest?: BotEventsArchiveManifest;
  readonly verifiedRows: number;
  readonly verifiedRuns: number;
}

interface RawBotEventRow {
  readonly run_id: string;
  readonly seq: number;
  readonly type: string;
  readonly payload_json: string;
  readonly prev_sha256: string;
  readonly sha256: string;
  readonly at: number;
}

interface ArchivedEventLine {
  readonly runId: string;
  readonly seq: number;
  readonly type: string;
  readonly payloadJson: string;
  readonly prevSha256: string;
  readonly sha256: string;
  readonly at: number;
}

interface RunAggregateRow {
  readonly run_id: string;
  readonly row_count: number;
  readonly min_at: number;
  readonly max_at: number;
}

interface RunStateRow {
  readonly run_id: string;
  readonly state: string;
  readonly updated_at: number;
  readonly finished_at: number | null;
}

interface EstopProtectionState {
  readonly active: boolean;
  readonly corrupt: boolean;
  readonly epoch: number | null;
  readonly startedAt: number;
}

interface NormalizedPolicy {
  readonly retentionDays: number;
  readonly maxRows: number;
  readonly archiveDir: string;
  readonly compress: boolean;
  readonly nowMs: number;
}

interface ProtectionClassification {
  readonly activeRunIds: ReadonlySet<string>;
  readonly unsealedDeliverableRunIds: ReadonlySet<string>;
  readonly estopProtectedRunIds: ReadonlySet<string>;
  readonly allProtectedRunIds: ReadonlySet<string>;
}

function sha256Hex(data: Buffer | string): string {
  return createHash("sha256").update(data).digest("hex");
}

function hasSqliteTable(db: DatabaseSync, tableName: string): boolean {
  const row = db
    .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
    .get(tableName) as { hit: number } | undefined;
  return Boolean(row);
}

function normalizeOptions(options: BotEventsRetentionOptions): NormalizedPolicy {
  const retentionDays = options.retentionDays ?? DEFAULT_BOT_EVENTS_RETENTION_DAYS;
  if (!Number.isFinite(retentionDays) || retentionDays <= 0) {
    throw new BotEventsRetentionError(
      "invalid_retention_policy",
      "retentionDays must be a finite number greater than 0",
    );
  }
  const maxRows = options.maxRows ?? DEFAULT_BOT_EVENTS_MAX_ROWS;
  if (!Number.isSafeInteger(maxRows) || maxRows < 0) {
    throw new BotEventsRetentionError(
      "invalid_retention_policy",
      "maxRows must be a non-negative safe integer",
    );
  }
  const trimmedDir = options.archiveDir.trim();
  if (trimmedDir.length === 0) {
    throw new BotEventsRetentionError("invalid_retention_policy", "archiveDir must be non-empty");
  }
  const nowMs = (options.nowMs ?? Date.now)();
  if (!Number.isSafeInteger(nowMs) || nowMs < 0) {
    throw new BotEventsRetentionError(
      "invalid_retention_policy",
      "nowMs must return a non-negative safe integer",
    );
  }
  return {
    retentionDays,
    maxRows,
    archiveDir: resolve(trimmedDir),
    compress: options.compress !== false,
    nowMs,
  };
}

function readEstopProtectionState(db: DatabaseSync): EstopProtectionState {
  if (!hasSqliteTable(db, "desk_flags")) {
    return { active: false, corrupt: false, epoch: null, startedAt: 0 };
  }
  const estopRow = db
    .prepare("SELECT value, updated_at FROM desk_flags WHERE key = 'estop'")
    .get() as { value: string; updated_at: number } | undefined;
  const epochRow = db
    .prepare("SELECT value, updated_at FROM desk_flags WHERE key = 'estop_epoch'")
    .get() as { value: string; updated_at: number } | undefined;

  if (estopRow === undefined) {
    return { active: false, corrupt: false, epoch: null, startedAt: 0 };
  }
  if (estopRow.value !== "0" && estopRow.value !== "1") {
    return { active: true, corrupt: true, epoch: null, startedAt: 0 };
  }
  if (estopRow.value === "0") {
    return { active: false, corrupt: false, epoch: null, startedAt: 0 };
  }

  let parsedEpoch: number | null = null;
  if (epochRow !== undefined) {
    const num = Number.parseInt(epochRow.value, 10);
    if (!Number.isSafeInteger(num) || num < 0 || String(num) !== epochRow.value.trim()) {
      return { active: true, corrupt: true, epoch: null, startedAt: 0 };
    }
    parsedEpoch = num;
  }

  const estopUpdated =
    Number.isSafeInteger(estopRow.updated_at) && estopRow.updated_at > 0 ? estopRow.updated_at : 0;
  const epochUpdated =
    epochRow && Number.isSafeInteger(epochRow.updated_at) && epochRow.updated_at > 0
      ? epochRow.updated_at
      : 0;
  const startedAt =
    estopUpdated > 0 && epochUpdated > 0
      ? Math.min(estopUpdated, epochUpdated)
      : Math.max(estopUpdated, epochUpdated);

  return { active: true, corrupt: false, epoch: parsedEpoch, startedAt };
}

function payloadMentionsEstopEpoch(payloadJson: string, activeEpoch: number | null): boolean {
  if (activeEpoch === null || activeEpoch <= 0) return false;
  try {
    const parsed = JSON.parse(payloadJson) as Record<string, unknown> | null;
    if (!parsed || typeof parsed !== "object") return false;
    return parsed.estopEpoch === activeEpoch || parsed.estop_epoch === activeEpoch;
  } catch {
    return false;
  }
}

function classifyProtectedRuns(
  db: DatabaseSync,
  aggregates: readonly RunAggregateRow[],
  runStates: ReadonlyMap<string, RunStateRow>,
): ProtectionClassification {
  const faults = readActiveVitestFaults();
  const activeRunIds = new Set<string>();
  const unsealedDeliverableRunIds = new Set<string>();
  const estopProtectedRunIds = new Set<string>();

  if (faults?.disableRetentionActiveRunGuard !== true) {
    const activeStepRuns = new Set<string>();
    if (hasSqliteTable(db, "bot_run_steps")) {
      const stepRows = db
        .prepare(
          "SELECT DISTINCT run_id FROM bot_run_steps WHERE state IN ('executing', 'uncertain')",
        )
        .all() as Array<{ readonly run_id: string }>;
      for (const row of stepRows) {
        activeStepRuns.add(row.run_id);
      }
    }
    for (const agg of aggregates) {
      const stateRow = runStates.get(agg.run_id);
      if (
        !stateRow ||
        !TERMINAL_BOT_RUN_STATES.has(stateRow.state) ||
        activeStepRuns.has(agg.run_id)
      ) {
        activeRunIds.add(agg.run_id);
      }
    }
  }

  if (
    faults?.disableRetentionUnsealedDeliverableGuard !== true &&
    hasSqliteTable(db, "bot_deliverables")
  ) {
    const unsealedRows = db
      .prepare(
        `SELECT DISTINCT run_id
         FROM bot_deliverables
         WHERE receipt_state != 'SEALED'
            OR sealed_sha256 IS NULL
            OR sealed_at IS NULL`,
      )
      .all() as Array<{ readonly run_id: string }>;
    for (const row of unsealedRows) {
      unsealedDeliverableRunIds.add(row.run_id);
    }
  }

  if (faults?.disableRetentionEstopGuard !== true) {
    const estop = readEstopProtectionState(db);
    if (estop.active) {
      if (estop.corrupt) {
        for (const agg of aggregates) {
          estopProtectedRunIds.add(agg.run_id);
        }
      } else {
        const eventCheckStmt = db.prepare(
          "SELECT type, payload_json FROM bot_run_events WHERE run_id = ?",
        );
        for (const agg of aggregates) {
          const stateRow = runStates.get(agg.run_id);
          if (stateRow?.state === "ESTOPPED") {
            estopProtectedRunIds.add(agg.run_id);
            continue;
          }
          if (
            estop.startedAt > 0 &&
            (agg.max_at >= estop.startedAt ||
              (stateRow !== undefined && stateRow.updated_at >= estop.startedAt))
          ) {
            estopProtectedRunIds.add(agg.run_id);
            continue;
          }
          const evRows = eventCheckStmt.all(agg.run_id) as Array<{
            readonly type: string;
            readonly payload_json: string;
          }>;
          for (const ev of evRows) {
            if (
              ev.type.toLowerCase().includes("estop") ||
              payloadMentionsEstopEpoch(ev.payload_json, estop.epoch)
            ) {
              estopProtectedRunIds.add(agg.run_id);
              break;
            }
          }
        }
      }
    }
  }

  const allProtectedRunIds = new Set<string>([
    ...activeRunIds,
    ...unsealedDeliverableRunIds,
    ...estopProtectedRunIds,
  ]);
  return {
    activeRunIds,
    unsealedDeliverableRunIds,
    estopProtectedRunIds,
    allProtectedRunIds,
  };
}

function loadRunAggregatesAndStates(db: DatabaseSync): {
  readonly aggregates: RunAggregateRow[];
  readonly runStates: Map<string, RunStateRow>;
  readonly totalRows: number;
} {
  const aggregates = db
    .prepare(
      `SELECT run_id, COUNT(*) AS row_count, MIN(at) AS min_at, MAX(at) AS max_at
       FROM bot_run_events
       GROUP BY run_id
       ORDER BY max_at ASC, run_id ASC`,
    )
    .all() as unknown as RunAggregateRow[];
  const runStates = new Map<string, RunStateRow>();
  if (hasSqliteTable(db, "bot_runs")) {
    const stateRows = db
      .prepare("SELECT run_id, state, updated_at, finished_at FROM bot_runs")
      .all() as unknown as RunStateRow[];
    for (const row of stateRows) {
      runStates.set(row.run_id, row);
    }
  }
  let totalRows = 0;
  for (const agg of aggregates) {
    totalRows += Number(agg.row_count);
  }
  return { aggregates, runStates, totalRows };
}

function formatArchiveTimestamp(ms: number): string {
  return new Date(ms)
    .toISOString()
    .replace(/[-:]/g, "")
    .replace(/\.\d{3}Z$/, (match) => `${match.slice(1, 4)}Z`);
}

function writeFileAtomicSync(targetPath: string, data: Buffer): void {
  const tmpPath = `${targetPath}.${randomBytes(6).toString("hex")}.tmp`;
  const fd = openSync(tmpPath, "wx", 0o600);
  try {
    let offset = 0;
    while (offset < data.length) {
      const written = writeSync(fd, data, offset, data.length - offset);
      if (written <= 0) {
        throw new Error("Short write while writing archive file");
      }
      offset += written;
    }
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
  renameSync(tmpPath, targetPath);
}

function isValidManifestShape(raw: unknown): raw is BotEventsArchiveManifest {
  if (!raw || typeof raw !== "object") return false;
  const m = raw as Record<string, unknown>;
  if (m.schema !== BOT_EVENTS_ARCHIVE_SCHEMA) return false;
  if (typeof m.createdAt !== "string" || typeof m.createdAtMs !== "number") return false;
  if (typeof m.archiveFile !== "string" || m.archiveFile.length === 0) return false;
  if (m.compression !== "gzip" && m.compression !== "none") return false;
  if (typeof m.archiveSha256 !== "string" || !/^[0-9a-f]{64}$/.test(m.archiveSha256)) return false;
  if (typeof m.ndjsonSha256 !== "string" || !/^[0-9a-f]{64}$/.test(m.ndjsonSha256)) return false;
  if (typeof m.archiveBytes !== "number" || m.archiveBytes < 0) return false;
  if (typeof m.ndjsonBytes !== "number" || m.ndjsonBytes < 0) return false;
  if (typeof m.rowCount !== "number" || !Number.isSafeInteger(m.rowCount) || m.rowCount < 1) {
    return false;
  }
  if (!Array.isArray(m.runIds) || !Array.isArray(m.runChains)) return false;
  return true;
}

export function verifyBotEventsArchive(
  archivePath: string,
  manifestPath: string,
): VerifyBotEventsArchiveResult {
  let manifestRaw: unknown;
  try {
    manifestRaw = JSON.parse(readFileSync(manifestPath, "utf8"));
  } catch {
    return {
      valid: false,
      reason: "Manifest file could not be read or parsed as JSON",
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }
  if (!isValidManifestShape(manifestRaw)) {
    return {
      valid: false,
      reason: "Manifest failed schema validation",
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }
  const manifest = manifestRaw;

  let archiveBytesBuf: Buffer;
  try {
    archiveBytesBuf = readFileSync(archivePath);
  } catch {
    return {
      valid: false,
      reason: "Archive file could not be read",
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }
  if (archiveBytesBuf.length !== manifest.archiveBytes) {
    return {
      valid: false,
      reason: `Archive size mismatch: expected ${manifest.archiveBytes}, got ${archiveBytesBuf.length}`,
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }
  const actualArchiveSha = sha256Hex(archiveBytesBuf);
  if (actualArchiveSha !== manifest.archiveSha256) {
    return {
      valid: false,
      reason: "Archive SHA-256 digest mismatch",
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }

  let ndjsonBuf: Buffer;
  try {
    ndjsonBuf = manifest.compression === "gzip" ? gunzipSync(archiveBytesBuf) : archiveBytesBuf;
  } catch {
    return {
      valid: false,
      reason: "Failed to decompress gzip archive",
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }
  if (ndjsonBuf.length !== manifest.ndjsonBytes) {
    return {
      valid: false,
      reason: `NDJSON byte length mismatch: expected ${manifest.ndjsonBytes}, got ${ndjsonBuf.length}`,
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }
  if (sha256Hex(ndjsonBuf) !== manifest.ndjsonSha256) {
    return {
      valid: false,
      reason: "NDJSON SHA-256 digest mismatch",
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }

  const lines = ndjsonBuf
    .toString("utf8")
    .split("\n")
    .filter((line) => line.length > 0);
  if (lines.length !== manifest.rowCount) {
    return {
      valid: false,
      reason: `NDJSON line count mismatch: expected ${manifest.rowCount}, got ${lines.length}`,
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }

  const byRun = new Map<string, ArchivedEventLine[]>();
  for (const line of lines) {
    let record: ArchivedEventLine;
    try {
      record = JSON.parse(line) as ArchivedEventLine;
    } catch {
      return {
        valid: false,
        reason: "Corrupt NDJSON record line",
        manifest,
        verifiedRows: 0,
        verifiedRuns: 0,
      };
    }
    if (
      typeof record.runId !== "string" ||
      typeof record.seq !== "number" ||
      typeof record.type !== "string" ||
      typeof record.payloadJson !== "string" ||
      typeof record.prevSha256 !== "string" ||
      typeof record.sha256 !== "string" ||
      typeof record.at !== "number"
    ) {
      return {
        valid: false,
        reason: "NDJSON record missing required event fields",
        manifest,
        verifiedRows: 0,
        verifiedRuns: 0,
      };
    }
    const bucket = byRun.get(record.runId);
    if (bucket) {
      bucket.push(record);
    } else {
      byRun.set(record.runId, [record]);
    }
  }

  if (byRun.size !== manifest.runChains.length) {
    return {
      valid: false,
      reason: "Archived run count does not match manifest runChains",
      manifest,
      verifiedRows: 0,
      verifiedRuns: 0,
    };
  }

  for (const chainMeta of manifest.runChains) {
    const events = byRun.get(chainMeta.runId);
    if (!events || events.length !== chainMeta.eventCount) {
      return {
        valid: false,
        reason: `Run ${chainMeta.runId} event count mismatch in archive`,
        manifest,
        verifiedRows: 0,
        verifiedRuns: 0,
      };
    }
    events.sort((a, b) => a.seq - b.seq);
    let expectedPrev = GENESIS_EVENT_SHA256;
    let expectedSeq = 1;
    for (const ev of events) {
      if (ev.seq !== expectedSeq || ev.prevSha256 !== expectedPrev) {
        return {
          valid: false,
          reason: `Hash chain break for run ${chainMeta.runId} at seq ${ev.seq}`,
          manifest,
          verifiedRows: 0,
          verifiedRuns: 0,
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
          reason: `Event sha256 mismatch for run ${chainMeta.runId} at seq ${ev.seq}`,
          manifest,
          verifiedRows: 0,
          verifiedRuns: 0,
        };
      }
      expectedPrev = ev.sha256;
      expectedSeq += 1;
    }
    if (expectedPrev !== chainMeta.headSha256) {
      return {
        valid: false,
        reason: `Head sha256 mismatch for run ${chainMeta.runId}`,
        manifest,
        verifiedRows: 0,
        verifiedRuns: 0,
      };
    }
  }

  return {
    valid: true,
    manifest,
    verifiedRows: lines.length,
    verifiedRuns: byRun.size,
  };
}

export function archiveAndPruneBotEvents(
  db: DatabaseSync,
  options: BotEventsRetentionOptions,
): BotEventsRetentionResult {
  const policy = normalizeOptions(options);
  if (!hasSqliteTable(db, "bot_run_events")) {
    throw new BotEventsRetentionError(
      "schema_missing",
      "Table bot_run_events does not exist; run Drizzle migrations first",
    );
  }

  const { aggregates, runStates, totalRows } = loadRunAggregatesAndStates(db);
  const protection = classifyProtectedRuns(db, aggregates, runStates);

  const cutoffMs = policy.nowMs - Math.floor(policy.retentionDays * MS_PER_DAY);
  const eligible: Array<{
    readonly runId: string;
    readonly rowCount: number;
    readonly effectiveAt: number;
  }> = [];

  for (const agg of aggregates) {
    if (protection.allProtectedRunIds.has(agg.run_id)) {
      continue;
    }
    const stateRow = runStates.get(agg.run_id);
    const effectiveAt = Math.max(
      Number(agg.max_at),
      stateRow?.finished_at ?? 0,
      stateRow?.updated_at ?? 0,
    );
    eligible.push({
      runId: agg.run_id,
      rowCount: Number(agg.row_count),
      effectiveAt,
    });
  }

  const selectedRunIds: string[] = [];
  const selectedRowCountByRun = new Map<string, number>();
  let selectedRows = 0;

  for (const item of eligible) {
    if (item.effectiveAt <= cutoffMs) {
      selectedRunIds.push(item.runId);
      selectedRowCountByRun.set(item.runId, item.rowCount);
      selectedRows += item.rowCount;
    }
  }

  const remainingEligible = eligible
    .filter((item) => !selectedRowCountByRun.has(item.runId))
    .sort((a, b) => a.effectiveAt - b.effectiveAt || (a.runId < b.runId ? -1 : 1));

  for (const item of remainingEligible) {
    if (totalRows - selectedRows <= policy.maxRows) {
      break;
    }
    selectedRunIds.push(item.runId);
    selectedRowCountByRun.set(item.runId, item.rowCount);
    selectedRows += item.rowCount;
  }

  const preservedSummary = Object.freeze({
    activeRunIds: Object.freeze([...protection.activeRunIds].sort()),
    unsealedDeliverableRunIds: Object.freeze([...protection.unsealedDeliverableRunIds].sort()),
    estopProtectedRunIds: Object.freeze([...protection.estopProtectedRunIds].sort()),
  });

  if (selectedRunIds.length === 0) {
    return {
      archivedRows: 0,
      deletedRows: 0,
      remainingRows: totalRows,
      archivedRunIds: Object.freeze([]),
      archivePath: null,
      manifestPath: null,
      manifest: null,
      preserved: preservedSummary,
    };
  }

  selectedRunIds.sort();
  const placeholders = selectedRunIds.map(() => "?").join(", ");
  const eventRows = db
    .prepare(
      `SELECT run_id, seq, type, payload_json, prev_sha256, sha256, at
       FROM bot_run_events
       WHERE run_id IN (${placeholders})
       ORDER BY at ASC, run_id ASC, seq ASC`,
    )
    .all(...selectedRunIds) as unknown as RawBotEventRow[];

  if (eventRows.length === 0) {
    return {
      archivedRows: 0,
      deletedRows: 0,
      remainingRows: totalRows,
      archivedRunIds: Object.freeze([]),
      archivePath: null,
      manifestPath: null,
      manifest: null,
      preserved: preservedSummary,
    };
  }

  const lines: string[] = [];
  const perRunEvents = new Map<string, RawBotEventRow[]>();
  let minEventAt = Number.POSITIVE_INFINITY;
  let maxEventAt = 0;

  for (const row of eventRows) {
    if (row.at < minEventAt) minEventAt = row.at;
    if (row.at > maxEventAt) maxEventAt = row.at;
    lines.push(
      JSON.stringify({
        runId: row.run_id,
        seq: row.seq,
        type: row.type,
        payloadJson: row.payload_json,
        prevSha256: row.prev_sha256,
        sha256: row.sha256,
        at: row.at,
      }),
    );
    const list = perRunEvents.get(row.run_id);
    if (list) {
      list.push(row);
    } else {
      perRunEvents.set(row.run_id, [row]);
    }
  }

  const runChains: BotEventArchiveRunChainSummary[] = [];
  for (const runId of selectedRunIds) {
    const events = perRunEvents.get(runId);
    if (!events || events.length === 0) continue;
    events.sort((a, b) => a.seq - b.seq);
    const first = events[0];
    const last = events[events.length - 1];
    if (!first || !last) continue;
    runChains.push({
      runId,
      eventCount: events.length,
      firstSeq: first.seq,
      lastSeq: last.seq,
      headSha256: last.sha256,
    });
  }

  const ndjsonBuf = Buffer.from(`${lines.join("\n")}\n`, "utf8");
  const ndjsonSha256 = sha256Hex(ndjsonBuf);
  const archiveBuf = policy.compress ? gzipSync(ndjsonBuf) : ndjsonBuf;
  const archiveSha256 = sha256Hex(archiveBuf);

  const stamp = formatArchiveTimestamp(policy.nowMs);
  const suffix = randomBytes(4).toString("hex");
  const baseName = `bot-events-${stamp}-${suffix}`;
  const archiveFileName = policy.compress ? `${baseName}.ndjson.gz` : `${baseName}.ndjson`;
  const manifestFileName = `${baseName}.manifest.json`;
  const archivePath = join(policy.archiveDir, archiveFileName);
  const manifestPath = join(policy.archiveDir, manifestFileName);

  const manifest: BotEventsArchiveManifest = Object.freeze({
    schema: BOT_EVENTS_ARCHIVE_SCHEMA,
    createdAt: new Date(policy.nowMs).toISOString(),
    createdAtMs: policy.nowMs,
    archiveFile: basename(archivePath),
    compression: policy.compress ? "gzip" : "none",
    archiveSha256,
    archiveBytes: archiveBuf.length,
    ndjsonSha256,
    ndjsonBytes: ndjsonBuf.length,
    rowCount: eventRows.length,
    runIds: Object.freeze([...selectedRunIds]),
    minEventAt: Number.isFinite(minEventAt) ? minEventAt : 0,
    maxEventAt,
    policy: Object.freeze({
      retentionDays: policy.retentionDays,
      maxRows: policy.maxRows,
    }),
    runChains: Object.freeze(runChains),
  });

  try {
    mkdirSync(policy.archiveDir, { recursive: true, mode: 0o700 });
    writeFileAtomicSync(archivePath, archiveBuf);
    writeFileAtomicSync(
      manifestPath,
      Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`, "utf8"),
    );
  } catch (error) {
    throw new BotEventsRetentionError(
      "archive_write_failed",
      `Failed to write bot events archive: ${error instanceof Error ? error.message : String(error)}`,
    );
  }

  const faults = readActiveVitestFaults();
  faults?.onBeforeRetentionArchiveVerify?.({ archivePath, manifestPath });

  if (faults?.disableRetentionArchiveVerifyBeforeDelete !== true) {
    const verification = verifyBotEventsArchive(archivePath, manifestPath);
    if (!verification.valid) {
      throw new BotEventsRetentionError(
        "archive_verification_failed",
        `Archive verification failed before deletion: ${verification.reason ?? "unknown error"}`,
      );
    }
  }

  const deletionOutcome = runInImmediateTx(db, () => {
    const fresh = loadRunAggregatesAndStates(db);
    const freshProtection = classifyProtectedRuns(db, fresh.aggregates, fresh.runStates);
    for (const runId of selectedRunIds) {
      if (freshProtection.allProtectedRunIds.has(runId)) {
        throw new BotEventsRetentionError(
          "concurrent_event_mutation",
          `Run ${runId} became protected before deletion commit`,
        );
      }
      const expectedCount = perRunEvents.get(runId)?.length ?? 0;
      const actualCount = (
        db.prepare("SELECT COUNT(*) AS cnt FROM bot_run_events WHERE run_id = ?").get(runId) as {
          cnt: number;
        }
      ).cnt;
      if (actualCount !== expectedCount) {
        throw new BotEventsRetentionError(
          "concurrent_event_mutation",
          `Run ${runId} event count changed during archival (${expectedCount} -> ${actualCount})`,
        );
      }
    }

    const deleteStmt = db.prepare("DELETE FROM bot_run_events WHERE run_id = ?");
    let deletedRows = 0;
    for (const runId of selectedRunIds) {
      const res = deleteStmt.run(runId);
      deletedRows += Number(res.changes);
    }
    if (deletedRows !== eventRows.length) {
      throw new BotEventsRetentionError(
        "concurrent_event_mutation",
        `Deleted row count ${deletedRows} does not match archived count ${eventRows.length}`,
      );
    }
    const remainingRows = (
      db.prepare("SELECT COUNT(*) AS cnt FROM bot_run_events").get() as { cnt: number }
    ).cnt;
    return { deletedRows, remainingRows };
  });

  return {
    archivedRows: eventRows.length,
    deletedRows: deletionOutcome.deletedRows,
    remainingRows: deletionOutcome.remainingRows,
    archivedRunIds: Object.freeze([...selectedRunIds]),
    archivePath,
    manifestPath,
    manifest,
    preserved: preservedSummary,
  };
}

export class BotEventsRetentionManager {
  private readonly db: DatabaseSync;
  private readonly options: BotEventsRetentionOptions;

  constructor(db: DatabaseSync, options: BotEventsRetentionOptions) {
    this.db = db;
    this.options = options;
  }

  run(): BotEventsRetentionResult {
    return archiveAndPruneBotEvents(this.db, this.options);
  }

  verifyArchive(archivePath: string, manifestPath: string): VerifyBotEventsArchiveResult {
    return verifyBotEventsArchive(archivePath, manifestPath);
  }
}
