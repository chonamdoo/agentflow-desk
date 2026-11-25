import type { DatabaseSync } from "node:sqlite";
import {
  type ShimCategory,
  type ShimFiringRow,
  type ShimRegistryEntry,
  ShimRegistryEntrySchema,
  type ShimReportInput,
  ShimReportInputSchema,
  type ShimReportOutput,
  ShimReportOutputSchema,
} from "@codeden/contracts";
import { computeShimReport as canonicalComputeShimReport } from "@codeden/providers";

export const BUILTIN_SHIM_ENTRIES: readonly ShimRegistryEntry[] = Object.freeze([
  {
    shimId: "mcp_tasks_polyfill",
    capability: "io.modelcontextprotocol/tasks",
    category: "polyfill",
  },
  {
    shimId: "mcp_skills_polyfill",
    capability: "io.modelcontextprotocol/skills",
    category: "polyfill",
  },
  {
    shimId: "mcp_files_polyfill",
    capability: "io.modelcontextprotocol/files",
    category: "polyfill",
  },
]);

export class UnregisteredShimError extends Error {
  readonly code = "unregistered_shim";
  readonly shimId: string;

  constructor(shimId: string) {
    super(`Unregistered shim_id: ${shimId}`);
    this.name = "UnregisteredShimError";
    this.shimId = shimId;
  }
}

interface PendingBucketDelta {
  readonly shimId: string;
  readonly bucketDay: string;
  readonly capability: string;
  readonly category: ShimCategory;
  evaluations: number;
  bypassed: number;
  firings: number;
  lastFiredAt: number | null;
}

const BUCKET_DAY_RE = /^\d{4}-\d{2}-\d{2}$/;

export function formatUtcBucketDay(timestampMs: number): string {
  return new Date(timestampMs).toISOString().slice(0, 10);
}

function startOfUtcDayMs(ymd: string): number {
  const [y, m, d] = ymd.split("-").map((n) => Number.parseInt(n, 10));
  return Date.UTC(y ?? 1970, (m ?? 1) - 1, d ?? 1, 0, 0, 0, 0);
}

export function computeShimReport(input: ShimReportInput): ShimReportOutput {
  const parsed = ShimReportInputSchema.parse(input);
  return ShimReportOutputSchema.parse(canonicalComputeShimReport(parsed));
}

export class ShimRegistry {
  private readonly entries = new Map<string, ShimRegistryEntry>();
  private readonly pending = new Map<string, PendingBucketDelta>();
  private continuousObservedSinceMs: number;

  constructor(
    initialEntries: readonly ShimRegistryEntry[] = BUILTIN_SHIM_ENTRIES,
    opts: { readonly observedSinceMs?: number } = {},
  ) {
    for (const entry of initialEntries) {
      this.register(entry);
    }
    this.continuousObservedSinceMs = opts.observedSinceMs ?? Date.now();
  }

  setObservedSinceMs(timestampMs: number): void {
    this.continuousObservedSinceMs = timestampMs;
  }

  register(entry: ShimRegistryEntry): void {
    const parsed = ShimRegistryEntrySchema.parse(entry);
    this.entries.set(parsed.shimId, parsed);
  }

  has(shimId: string): boolean {
    return this.entries.has(shimId);
  }

  get(shimId: string): ShimRegistryEntry | undefined {
    return this.entries.get(shimId);
  }

  list(): readonly ShimRegistryEntry[] {
    return [...this.entries.values()];
  }

  assertRegistered(shimId: string): ShimRegistryEntry {
    const entry = this.entries.get(shimId);
    if (!entry) {
      throw new UnregisteredShimError(shimId);
    }
    return entry;
  }

  private ensureDelta(shimId: string, bucketDay: string): PendingBucketDelta {
    const entry = this.assertRegistered(shimId);
    if (!BUCKET_DAY_RE.test(bucketDay)) {
      throw new Error(`Invalid bucket_day format: ${bucketDay}`);
    }
    const key = `${shimId}\0${bucketDay}`;
    let delta = this.pending.get(key);
    if (!delta) {
      delta = {
        shimId,
        bucketDay,
        capability: entry.capability,
        category: entry.category,
        evaluations: 0,
        bypassed: 0,
        firings: 0,
        lastFiredAt: null,
      };
      this.pending.set(key, delta);
    }
    return delta;
  }

  recordEvaluation(
    shimId: string,
    mode: "native" | "extension" | "unavailable",
    bucketDay: string,
    timestampMs?: number,
  ): void {
    const delta = this.ensureDelta(shimId, bucketDay);
    delta.evaluations += 1;
    if (mode === "native") {
      delta.bypassed += 1;
    }
    if (timestampMs !== undefined && timestampMs < this.continuousObservedSinceMs) {
      this.continuousObservedSinceMs = timestampMs;
    }
  }

  recordFiring(shimId: string, bucketDay: string, firedAtMs = Date.now()): void {
    const delta = this.ensureDelta(shimId, bucketDay);
    delta.firings += 1;
    delta.lastFiredAt =
      delta.lastFiredAt === null ? firedAtMs : Math.max(delta.lastFiredAt, firedAtMs);
    if (firedAtMs < this.continuousObservedSinceMs) {
      this.continuousObservedSinceMs = firedAtMs;
    }
  }

  pendingSnapshots(): readonly PendingBucketDelta[] {
    return [...this.pending.values()].map((d) => ({ ...d }));
  }

  private applyPendingFlushInTx(db: DatabaseSync, items: readonly PendingBucketDelta[]): void {
    const stmt = db.prepare(`
      INSERT INTO shim_firings (
        shim_id,
        bucket_day,
        capability,
        category,
        evaluations,
        bypassed,
        firings,
        bucket_complete,
        last_fired_at
      ) VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?)
      ON CONFLICT(shim_id, bucket_day) DO UPDATE SET
        evaluations = shim_firings.evaluations + excluded.evaluations,
        bypassed = shim_firings.bypassed + excluded.bypassed,
        firings = shim_firings.firings + excluded.firings,
        last_fired_at = CASE
          WHEN shim_firings.last_fired_at IS NULL THEN excluded.last_fired_at
          WHEN excluded.last_fired_at IS NULL THEN shim_firings.last_fired_at
          WHEN excluded.last_fired_at > shim_firings.last_fired_at THEN excluded.last_fired_at
          ELSE shim_firings.last_fired_at
        END
    `);
    for (const item of items) {
      stmt.run(
        item.shimId,
        item.bucketDay,
        item.capability,
        item.category,
        item.evaluations,
        item.bypassed,
        item.firings,
        item.lastFiredAt,
      );
    }
  }

  private applySealBeforeInTx(db: DatabaseSync, currentBucketDay: string): number {
    const candidates = db
      .prepare(
        "SELECT DISTINCT bucket_day FROM shim_firings WHERE bucket_day < ? AND bucket_complete = 0 ORDER BY bucket_day ASC",
      )
      .all(currentBucketDay) as Array<{ readonly bucket_day: string }>;
    let updated = 0;
    const sealStmt = db.prepare(
      "UPDATE shim_firings SET bucket_complete = 1 WHERE bucket_day = ? AND bucket_complete = 0",
    );
    for (const row of candidates) {
      if (!BUCKET_DAY_RE.test(row.bucket_day)) continue;
      const dayStart = startOfUtcDayMs(row.bucket_day);
      if (dayStart >= this.continuousObservedSinceMs) {
        const res = sealStmt.run(row.bucket_day);
        updated += Number(res.changes);
      }
    }
    return updated;
  }

  flushAndSealBefore(
    db: DatabaseSync,
    currentBucketDay: string,
    nowMs?: number,
  ): { readonly flushed: number; readonly sealed: number } {
    if (!BUCKET_DAY_RE.test(currentBucketDay)) {
      throw new Error(`Invalid bucket_day format: ${currentBucketDay}`);
    }
    if (nowMs !== undefined && nowMs < this.continuousObservedSinceMs) {
      this.continuousObservedSinceMs = nowMs;
    }
    const items = [...this.pending.values()];
    db.exec("BEGIN IMMEDIATE");
    try {
      if (items.length > 0) {
        this.applyPendingFlushInTx(db, items);
      }
      const sealed = this.applySealBeforeInTx(db, currentBucketDay);
      db.exec("COMMIT");
      this.pending.clear();
      return { flushed: items.length, sealed };
    } catch (error) {
      db.exec("ROLLBACK");
      throw error;
    }
  }

  flushToDb(db: DatabaseSync): number {
    if (this.pending.size === 0) return 0;
    const items = [...this.pending.values()];
    db.exec("BEGIN IMMEDIATE");
    try {
      this.applyPendingFlushInTx(db, items);
      db.exec("COMMIT");
      this.pending.clear();
      return items.length;
    } catch (error) {
      db.exec("ROLLBACK");
      throw error;
    }
  }

  markCompletedBucketsBefore(db: DatabaseSync, currentBucketDay: string, nowMs?: number): number {
    if (!BUCKET_DAY_RE.test(currentBucketDay)) {
      throw new Error(`Invalid bucket_day format: ${currentBucketDay}`);
    }
    if (nowMs !== undefined && nowMs < this.continuousObservedSinceMs) {
      this.continuousObservedSinceMs = nowMs;
    }

    db.exec("BEGIN IMMEDIATE");
    try {
      const updated = this.applySealBeforeInTx(db, currentBucketDay);
      db.exec("COMMIT");
      return updated;
    } catch (error) {
      db.exec("ROLLBACK");
      throw error;
    }
  }

  readRowsFromDb(db: DatabaseSync): ShimFiringRow[] {
    const rows = db
      .prepare(
        `SELECT shim_id, bucket_day, capability, category, evaluations, bypassed, firings, bucket_complete, last_fired_at
           FROM shim_firings
          ORDER BY shim_id ASC, bucket_day ASC`,
      )
      .all() as Array<{
      readonly shim_id: string;
      readonly bucket_day: string;
      readonly capability: string;
      readonly category: ShimCategory;
      readonly evaluations: number;
      readonly bypassed: number;
      readonly firings: number;
      readonly bucket_complete: number;
      readonly last_fired_at: number | null;
    }>;
    return rows.map((r) => ({
      shimId: r.shim_id,
      bucketDay: r.bucket_day,
      capability: r.capability,
      category: r.category,
      evaluations: r.evaluations,
      bypassed: r.bypassed,
      firings: r.firings,
      bucketComplete: r.bucket_complete === 1,
      lastFiredAt: r.last_fired_at,
    }));
  }

  generateReportFromDb(
    db: DatabaseSync,
    opts: { readonly today: string; readonly zeroDays: number; readonly minEvaluations: number },
  ): ShimReportOutput {
    this.flushToDb(db);
    return computeShimReport({
      today: opts.today,
      zeroDays: opts.zeroDays,
      minEvaluations: opts.minEvaluations,
      registry: [...this.list()],
      rows: this.readRowsFromDb(db),
    });
  }
}
