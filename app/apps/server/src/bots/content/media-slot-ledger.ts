import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type ExternalEffectKeyInput,
  ExternalEffectKeyInputSchema,
  type ExternalEffectRecord,
  ExternalEffectRecordSchema,
  type P45ExternalEffectKind,
  P45ExternalEffectKindSchema,
  type P45ExternalEffectState,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInSavepointTx } from "../runtime/run-fsm";

export const DEFAULT_MEDIA_SLOTS_PER_RUN = 4;
export const HARD_MEDIA_SLOTS_PER_RUN = 8;
export const HTTP_MEDIA_TARGET_PREFIX = "http-media:";

export function formatHttpMediaTarget(adapterId: string, model: string): string {
  return `${HTTP_MEDIA_TARGET_PREFIX}${adapterId}:${model}`;
}

export function isHttpMediaTarget(targetChannelOrRecipient: string): boolean {
  return targetChannelOrRecipient.startsWith(HTTP_MEDIA_TARGET_PREFIX);
}

export function isHttpMediaEffect(
  effect: Pick<ExternalEffectRecord, "targetChannelOrRecipient">,
): boolean {
  return isHttpMediaTarget(effect.targetChannelOrRecipient);
}

export const BOT_EXTERNAL_EFFECTS_SCHEMA_STATEMENTS: readonly string[] = [
  `CREATE TABLE IF NOT EXISTS bot_external_effects (
    effect_id TEXT PRIMARY KEY CHECK (length(effect_id) = 64 AND effect_id NOT GLOB '*[^0-9a-f]*'),
    bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
    run_id TEXT NOT NULL CHECK (length(trim(run_id)) > 0),
    slot_index INTEGER NOT NULL CHECK (slot_index >= 0 AND slot_index < 8),
    kind TEXT NOT NULL CHECK (kind IN ('image', 'video', 'tts', 'post')),
    state TEXT NOT NULL CHECK (state IN ('reserved', 'submitted', 'committed', 'uncertain', 'released')),
    account_id TEXT NOT NULL CHECK (length(trim(account_id)) > 0),
    target_channel TEXT NOT NULL CHECK (length(trim(target_channel)) > 0),
    approved_intent_sha256 TEXT NOT NULL CHECK (length(approved_intent_sha256) = 64 AND approved_intent_sha256 NOT GLOB '*[^0-9a-f]*'),
    artifact_sha256 TEXT NOT NULL CHECK (length(artifact_sha256) = 64 AND artifact_sha256 NOT GLOB '*[^0-9a-f]*'),
    estimated_cost_micros INTEGER NOT NULL CHECK (estimated_cost_micros >= 0),
    pending_cost_micros INTEGER NOT NULL CHECK (pending_cost_micros >= 0),
    confirmed_cost_micros INTEGER NOT NULL CHECK (confirmed_cost_micros >= 0),
    remote_job_id TEXT,
    remote_receipt_id TEXT,
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    CHECK (state != 'committed' OR (pending_cost_micros = 0 AND remote_receipt_id IS NOT NULL)),
    CHECK (state != 'released' OR (pending_cost_micros = 0 AND confirmed_cost_micros = 0)),
    UNIQUE (run_id, slot_index)
  );`,
  `CREATE INDEX IF NOT EXISTS bot_external_effects_bot_state_idx
    ON bot_external_effects(bot_id, state);`,
  `CREATE INDEX IF NOT EXISTS bot_external_effects_run_idx
    ON bot_external_effects(run_id, slot_index);`,
];

export function runInP45Savepoint<T>(db: DatabaseSync, fn: () => T): T {
  return runInSavepointTx(db, fn);
}

export const runInMediaSavepoint = runInP45Savepoint;

export function initBotExternalEffectsSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, ["bot_external_effects"], (database) => {
    for (const stmt of BOT_EXTERNAL_EFFECTS_SCHEMA_STATEMENTS) {
      database.exec(stmt);
    }
  });
}

export function computeExternalEffectId(rawInput: ExternalEffectKeyInput): string {
  const parsed = ExternalEffectKeyInputSchema.parse(rawInput);
  const canonical = JSON.stringify([
    parsed.accountId,
    parsed.targetChannelOrRecipient,
    parsed.approvedIntentSha256,
    parsed.artifactSha256,
  ]);
  return createHash("sha256").update(canonical, "utf8").digest("hex");
}

function normalizeOptionalRemoteId(
  value: string | null | undefined,
  fieldName: string,
): string | null {
  if (value === undefined || value === null) return null;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > 256) {
    throw new RangeError(`${fieldName} must be between 1 and 256 non-whitespace characters`);
  }
  return trimmed;
}

function normalizeRequiredRemoteId(value: string, fieldName: string): string {
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > 256) {
    throw new RangeError(`${fieldName} must be between 1 and 256 non-whitespace characters`);
  }
  return trimmed;
}

interface EffectRow {
  effect_id: string;
  bot_id: string;
  run_id: string;
  slot_index: number;
  kind: P45ExternalEffectKind;
  state: P45ExternalEffectState;
  account_id: string;
  target_channel: string;
  approved_intent_sha256: string;
  artifact_sha256: string;
  estimated_cost_micros: number;
  pending_cost_micros: number;
  confirmed_cost_micros: number;
  remote_job_id: string | null;
  remote_receipt_id: string | null;
  updated_at: number;
}

function rowToRecord(row: EffectRow): ExternalEffectRecord {
  return ExternalEffectRecordSchema.parse({
    effectId: row.effect_id,
    botId: row.bot_id,
    runId: row.run_id,
    slotIndex: Number(row.slot_index),
    kind: row.kind,
    state: row.state,
    accountId: row.account_id,
    targetChannelOrRecipient: row.target_channel,
    approvedIntentSha256: row.approved_intent_sha256,
    artifactSha256: row.artifact_sha256,
    estimatedCostMicros: Number(row.estimated_cost_micros),
    pendingCostMicros: Number(row.pending_cost_micros),
    confirmedCostMicros: Number(row.confirmed_cost_micros),
    remoteJobId: row.remote_job_id,
    remoteReceiptId: row.remote_receipt_id,
    updatedAt: Number(row.updated_at),
  });
}

export interface ReserveExternalEffectInput extends ExternalEffectKeyInput {
  readonly botId: string;
  readonly runId: string;
  readonly slotIndex: number;
  readonly kind: P45ExternalEffectKind;
  readonly estimatedCostMicros: number;
  readonly budgetCeilingMicros: number;
  readonly maxSlotsPerRun?: number;
  readonly nowMs?: number;
}

export type ReserveExternalEffectResult =
  | { readonly status: "reserved"; readonly record: ExternalEffectRecord }
  | { readonly status: "already_reserved"; readonly record: ExternalEffectRecord }
  | { readonly status: "already_committed"; readonly record: ExternalEffectRecord }
  | { readonly status: "blocked_uncertain"; readonly record: ExternalEffectRecord }
  | { readonly status: "rejected_slot_cap"; readonly message: string }
  | {
      readonly status: "rejected_slot_conflict";
      readonly existingEffectId: string;
      readonly message: string;
    }
  | {
      readonly status: "rejected_budget_ceiling";
      readonly currentTotalMicros: number;
      readonly estimatedCostMicros: number;
      readonly budgetCeilingMicros: number;
      readonly message: string;
    };

export interface BotEffectBudgetSummary {
  readonly confirmedCostMicros: number;
  readonly pendingCostMicros: number;
  readonly totalCostMicros: number;
}

export interface ReleaseSubmittedOptions {
  readonly evidence?: string;
  readonly now?: number;
  readonly nowMs?: number;
}

export interface ListActiveSubmittedEffectsOptions {
  readonly botId?: string;
  readonly runId?: string;
  readonly kind?: P45ExternalEffectKind;
}

export class MediaSlotLedger {
  private readonly db: DatabaseSync;
  private readonly nowMs: () => number;

  constructor(options: { db: DatabaseSync; nowMs?: () => number }) {
    this.db = options.db;
    this.nowMs = options.nowMs ?? (() => Date.now());
    initBotExternalEffectsSchema(this.db);
  }

  getEffect(effectId: string): ExternalEffectRecord | null {
    const row = this.db
      .prepare("SELECT * FROM bot_external_effects WHERE effect_id = ?")
      .get(effectId) as EffectRow | undefined;
    return row ? rowToRecord(row) : null;
  }

  listByRun(runId: string): ExternalEffectRecord[] {
    const rows = this.db
      .prepare("SELECT * FROM bot_external_effects WHERE run_id = ? ORDER BY slot_index ASC")
      .all(runId) as unknown as EffectRow[];
    return rows.map(rowToRecord);
  }

  listByStates(states: readonly P45ExternalEffectState[], botId?: string): ExternalEffectRecord[] {
    if (states.length === 0) return [];
    const placeholders = states.map(() => "?").join(", ");
    if (botId) {
      const rows = this.db
        .prepare(
          `SELECT * FROM bot_external_effects
           WHERE bot_id = ? AND state IN (${placeholders})
           ORDER BY updated_at ASC, effect_id ASC`,
        )
        .all(botId, ...states) as unknown as EffectRow[];
      return rows.map(rowToRecord);
    }
    const rows = this.db
      .prepare(
        `SELECT * FROM bot_external_effects
         WHERE state IN (${placeholders})
         ORDER BY updated_at ASC, effect_id ASC`,
      )
      .all(...states) as unknown as EffectRow[];
    return rows.map(rowToRecord);
  }

  listActiveSubmittedEffects(opts?: ListActiveSubmittedEffectsOptions): ExternalEffectRecord[] {
    const conditions: string[] = ["state = 'submitted'"];
    const params: string[] = [];

    if (opts?.botId !== undefined) {
      const botId = opts.botId.trim();
      if (!botId) return [];
      conditions.push("bot_id = ?");
      params.push(botId);
    }
    if (opts?.runId !== undefined) {
      const runId = opts.runId.trim();
      if (!runId) return [];
      conditions.push("run_id = ?");
      params.push(runId);
    }
    if (opts?.kind !== undefined) {
      const kind = P45ExternalEffectKindSchema.parse(opts.kind);
      conditions.push("kind = ?");
      params.push(kind);
    }

    const rows = this.db
      .prepare(
        `SELECT * FROM bot_external_effects
         WHERE ${conditions.join(" AND ")}
         ORDER BY updated_at ASC, effect_id ASC`,
      )
      .all(...params) as unknown as EffectRow[];
    return rows.map(rowToRecord);
  }

  listUncertainEffectsForRun(runId: string): ExternalEffectRecord[] {
    const trimmedRunId = runId.trim();
    if (!trimmedRunId) return [];
    const rows = this.db
      .prepare(
        `SELECT * FROM bot_external_effects
         WHERE run_id = ? AND state = 'uncertain'
         ORDER BY slot_index ASC, effect_id ASC`,
      )
      .all(trimmedRunId) as unknown as EffectRow[];
    return rows.map(rowToRecord);
  }

  getBudgetUsage(botId: string): BotEffectBudgetSummary {
    const row = this.db
      .prepare(
        `SELECT
           COALESCE(SUM(confirmed_cost_micros), 0) AS confirmed_sum,
           COALESCE(SUM(pending_cost_micros), 0) AS pending_sum
         FROM bot_external_effects
         WHERE bot_id = ? AND state IN ('reserved', 'submitted', 'committed', 'uncertain')`,
      )
      .get(botId) as { confirmed_sum: number; pending_sum: number };
    const confirmedCostMicros = Number(row.confirmed_sum);
    const pendingCostMicros = Number(row.pending_sum);
    return {
      confirmedCostMicros,
      pendingCostMicros,
      totalCostMicros: confirmedCostMicros + pendingCostMicros,
    };
  }

  reserveEffect(input: ReserveExternalEffectInput): ReserveExternalEffectResult {
    const botId = input.botId.trim();
    const runId = input.runId.trim();
    if (!botId || !runId || botId.length > 128 || runId.length > 128) {
      throw new RangeError("botId and runId must be 1..128 non-whitespace characters");
    }
    P45ExternalEffectKindSchema.parse(input.kind);
    if (
      !Number.isSafeInteger(input.estimatedCostMicros) ||
      input.estimatedCostMicros < 0 ||
      !Number.isSafeInteger(input.budgetCeilingMicros) ||
      input.budgetCeilingMicros < 0
    ) {
      throw new RangeError("Cost and budget values must be non-negative safe integers");
    }
    const requestedMaxSlots = input.maxSlotsPerRun ?? DEFAULT_MEDIA_SLOTS_PER_RUN;
    if (
      !Number.isSafeInteger(requestedMaxSlots) ||
      requestedMaxSlots < 1 ||
      requestedMaxSlots > HARD_MEDIA_SLOTS_PER_RUN
    ) {
      throw new RangeError(`maxSlotsPerRun must be between 1 and ${HARD_MEDIA_SLOTS_PER_RUN}`);
    }
    if (!Number.isSafeInteger(input.slotIndex) || input.slotIndex < 0) {
      throw new RangeError("slotIndex must be a non-negative safe integer");
    }

    const keyFields = ExternalEffectKeyInputSchema.parse({
      accountId: input.accountId,
      targetChannelOrRecipient: input.targetChannelOrRecipient,
      approvedIntentSha256: input.approvedIntentSha256,
      artifactSha256: input.artifactSha256,
    });
    const effectId = computeExternalEffectId(keyFields);
    const now = input.nowMs ?? this.nowMs();

    return runInP45Savepoint(this.db, () => {
      const existing = this.getEffect(effectId);
      if (existing) {
        if (existing.state === "committed") {
          return { status: "already_committed", record: existing };
        }
        if (existing.state === "submitted" || existing.state === "uncertain") {
          return { status: "blocked_uncertain", record: existing };
        }
        if (existing.state === "reserved") {
          return { status: "already_reserved", record: existing };
        }
      }

      if (input.slotIndex >= requestedMaxSlots) {
        return {
          status: "rejected_slot_cap",
          message: `Slot index ${input.slotIndex} exceeds run slot cap ${requestedMaxSlots}`,
        };
      }

      const occupiedSlot = this.db
        .prepare(
          "SELECT effect_id FROM bot_external_effects WHERE run_id = ? AND slot_index = ? AND effect_id != ?",
        )
        .get(runId, input.slotIndex, effectId) as { effect_id: string } | undefined;
      if (occupiedSlot) {
        return {
          status: "rejected_slot_conflict",
          existingEffectId: occupiedSlot.effect_id,
          message: `Slot ${input.slotIndex} in run ${runId} is already bound to effect ${occupiedSlot.effect_id}`,
        };
      }

      const activeRunSlots = (
        this.db
          .prepare(
            "SELECT COUNT(*) AS cnt FROM bot_external_effects WHERE run_id = ? AND state != 'released'",
          )
          .get(runId) as { cnt: number }
      ).cnt;
      if (activeRunSlots >= requestedMaxSlots) {
        return {
          status: "rejected_slot_cap",
          message: `Run ${runId} reached media slot cap (${requestedMaxSlots})`,
        };
      }

      const budget = this.getBudgetUsage(botId);
      if (budget.totalCostMicros + input.estimatedCostMicros > input.budgetCeilingMicros) {
        return {
          status: "rejected_budget_ceiling",
          currentTotalMicros: budget.totalCostMicros,
          estimatedCostMicros: input.estimatedCostMicros,
          budgetCeilingMicros: input.budgetCeilingMicros,
          message: `Effect cost (${input.estimatedCostMicros}) plus committed/pending (${budget.totalCostMicros}) exceeds budget ceiling (${input.budgetCeilingMicros})`,
        };
      }

      if (existing && existing.state === "released") {
        this.db
          .prepare(
            `UPDATE bot_external_effects
             SET bot_id = ?, run_id = ?, slot_index = ?, kind = ?, state = 'reserved',
                 estimated_cost_micros = ?, pending_cost_micros = ?, confirmed_cost_micros = 0,
                 remote_job_id = NULL, remote_receipt_id = NULL, updated_at = ?
             WHERE effect_id = ? AND state = 'released'`,
          )
          .run(
            botId,
            runId,
            input.slotIndex,
            input.kind,
            input.estimatedCostMicros,
            input.estimatedCostMicros,
            now,
            effectId,
          );
      } else {
        this.db
          .prepare(
            `INSERT INTO bot_external_effects (
               effect_id, bot_id, run_id, slot_index, kind, state,
               account_id, target_channel, approved_intent_sha256, artifact_sha256,
               estimated_cost_micros, pending_cost_micros, confirmed_cost_micros,
               remote_job_id, remote_receipt_id, updated_at
             ) VALUES (?, ?, ?, ?, ?, 'reserved', ?, ?, ?, ?, ?, ?, 0, NULL, NULL, ?)`,
          )
          .run(
            effectId,
            botId,
            runId,
            input.slotIndex,
            input.kind,
            keyFields.accountId,
            keyFields.targetChannelOrRecipient,
            keyFields.approvedIntentSha256,
            keyFields.artifactSha256,
            input.estimatedCostMicros,
            input.estimatedCostMicros,
            now,
          );
      }
      const created = this.getEffect(effectId);
      if (!created) {
        throw new Error(`Failed to persist reserved effect ${effectId}`);
      }
      return { status: "reserved", record: created };
    });
  }

  markSubmitted(
    effectId: string,
    options?: { remoteJobId?: string | null; nowMs?: number },
  ): ExternalEffectRecord {
    const normalizedJobId = normalizeOptionalRemoteId(options?.remoteJobId, "remoteJobId");
    const now = options?.nowMs ?? this.nowMs();
    return runInP45Savepoint(this.db, () => {
      const res = this.db
        .prepare(
          `UPDATE bot_external_effects
           SET state = 'submitted',
               remote_job_id = COALESCE(?, remote_job_id),
               updated_at = ?
           WHERE effect_id = ? AND state = 'reserved'`,
        )
        .run(normalizedJobId, now, effectId);
      if (Number(res.changes) !== 1) {
        throw new Error(`Cannot transition effect ${effectId} to submitted`);
      }
      const updated = this.getEffect(effectId);
      if (!updated) throw new Error(`Missing effect ${effectId}`);
      return updated;
    });
  }

  markCommitted(
    effectId: string,
    options: {
      remoteReceiptId: string;
      confirmedCostMicros?: number;
      remoteJobId?: string | null;
      nowMs?: number;
    },
  ): ExternalEffectRecord {
    const receiptId = normalizeRequiredRemoteId(options.remoteReceiptId, "remoteReceiptId");
    const normalizedJobId = normalizeOptionalRemoteId(options.remoteJobId, "remoteJobId");
    const now = options.nowMs ?? this.nowMs();
    return runInP45Savepoint(this.db, () => {
      const existing = this.getEffect(effectId);
      if (!existing) {
        throw new Error(`Unknown effect ${effectId}`);
      }
      const confirmedCost = options.confirmedCostMicros ?? existing.estimatedCostMicros;
      if (!Number.isSafeInteger(confirmedCost) || confirmedCost < 0) {
        throw new RangeError("confirmedCostMicros must be a non-negative safe integer");
      }
      const res = this.db
        .prepare(
          `UPDATE bot_external_effects
           SET state = 'committed',
               pending_cost_micros = 0,
               confirmed_cost_micros = ?,
               remote_job_id = COALESCE(?, remote_job_id),
               remote_receipt_id = ?,
               updated_at = ?
           WHERE effect_id = ? AND state IN ('reserved', 'submitted', 'uncertain')`,
        )
        .run(confirmedCost, normalizedJobId, receiptId, now, effectId);
      if (Number(res.changes) !== 1) {
        throw new Error(`Cannot transition effect ${effectId} from ${existing.state} to committed`);
      }
      const updated = this.getEffect(effectId);
      if (!updated) throw new Error(`Missing effect ${effectId}`);
      return updated;
    });
  }

  markUncertain(
    effectId: string,
    options?: { remoteJobId?: string | null; nowMs?: number },
  ): ExternalEffectRecord {
    const normalizedJobId = normalizeOptionalRemoteId(options?.remoteJobId, "remoteJobId");
    const now = options?.nowMs ?? this.nowMs();
    return runInP45Savepoint(this.db, () => {
      const existing = this.getEffect(effectId);
      if (!existing) {
        throw new Error(`Unknown effect ${effectId}`);
      }
      if (existing.state === "uncertain") {
        if (normalizedJobId && existing.remoteJobId !== normalizedJobId) {
          this.db
            .prepare(
              "UPDATE bot_external_effects SET remote_job_id = ?, updated_at = ? WHERE effect_id = ?",
            )
            .run(normalizedJobId, now, effectId);
          return this.getEffect(effectId) ?? existing;
        }
        return existing;
      }
      const res = this.db
        .prepare(
          `UPDATE bot_external_effects
           SET state = 'uncertain',
               pending_cost_micros = estimated_cost_micros,
               remote_job_id = COALESCE(?, remote_job_id),
               updated_at = ?
           WHERE effect_id = ? AND state IN ('reserved', 'submitted')`,
        )
        .run(normalizedJobId, now, effectId);
      if (Number(res.changes) !== 1) {
        throw new Error(`Cannot transition effect ${effectId} from ${existing.state} to uncertain`);
      }
      const updated = this.getEffect(effectId);
      if (!updated) throw new Error(`Missing effect ${effectId}`);
      return updated;
    });
  }

  releaseReservation(effectId: string, nowMs?: number): ExternalEffectRecord {
    const now = nowMs ?? this.nowMs();
    return runInP45Savepoint(this.db, () => {
      const res = this.db
        .prepare(
          `UPDATE bot_external_effects
           SET state = 'released',
               pending_cost_micros = 0,
               confirmed_cost_micros = 0,
               updated_at = ?
           WHERE effect_id = ? AND state = 'reserved'`,
        )
        .run(now, effectId);
      if (Number(res.changes) !== 1) {
        throw new Error(
          `Cannot release effect ${effectId}: only pre-network reserved effects can be released`,
        );
      }
      const updated = this.getEffect(effectId);
      if (!updated) throw new Error(`Missing effect ${effectId}`);
      return updated;
    });
  }

  releaseSubmitted(effectId: string, opts?: ReleaseSubmittedOptions): ExternalEffectRecord {
    const now = opts?.now ?? opts?.nowMs ?? this.nowMs();
    if (!Number.isSafeInteger(now) || now < 0) {
      throw new RangeError("now must be a non-negative safe integer");
    }
    return runInP45Savepoint(this.db, () => {
      const existing = this.getEffect(effectId);
      if (!existing) {
        throw new Error(`Unknown effect ${effectId}`);
      }
      if (existing.state !== "submitted") {
        throw new Error(
          `Cannot release submitted effect ${effectId} from state ${existing.state}: only submitted effects can be released via releaseSubmitted`,
        );
      }
      const res = this.db
        .prepare(
          `UPDATE bot_external_effects
           SET state = 'released',
               pending_cost_micros = 0,
               confirmed_cost_micros = 0,
               updated_at = ?
           WHERE effect_id = ? AND state = 'submitted'`,
        )
        .run(now, effectId);
      if (Number(res.changes) !== 1) {
        throw new Error(
          `Cannot release submitted effect ${effectId}: only submitted effects can be released via releaseSubmitted`,
        );
      }
      const updated = this.getEffect(effectId);
      if (!updated) throw new Error(`Missing effect ${effectId}`);
      return updated;
    });
  }
}
