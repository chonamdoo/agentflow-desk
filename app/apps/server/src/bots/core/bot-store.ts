import { randomUUID } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import {
  type ActionDescriptor,
  type ApprovalChannel,
  type AutonomyLevel,
  AutonomyLevelSchema,
  type BotApproval,
  BotCapabilitySchema,
  BotConnectionSchema,
  BotGuardSchema,
  type BotKind,
  BotKindSchema,
  type BotMediaStepParams,
  BotMediaStepParamsSchema,
  type BotRecord,
  type BotSkill,
  BotSkillSchema,
  BotSlugSchema,
  type BotState,
  type EstopClearChannel,
  EstopClearChannelSchema,
  type ExecTier,
  ExecTierSchema,
  type PolicySnapshot,
  type ProviderBinding,
  ProviderBindingSchema,
  Sha256HexSchema,
} from "@codeden/contracts/bots";
import {
  type ApprovalActionClass,
  approveRequestRecord,
  type ConsumeApprovalResult,
  type CreateApprovalInput,
  consumeApprovalRecord,
  createApprovalRequestRecord,
  expireStaleApprovalsRecord,
  mapApprovalRow,
} from "./bot-approvals-store";
import {
  type AuthorizeActionResult,
  authorizeActionAtomic,
  consumeGuardAllowanceRecord,
  type GuardAllowanceConsumeResult,
} from "./bot-guard-ledger";
import { initBotCoreSchema } from "./bot-schema";
import {
  buildPolicySnapshotInTx,
  buildPolicySnapshotRecord,
  loadBotCapabilities,
  loadBotConnections,
  loadBotGuards,
  loadBotRecord,
  mapBotRow,
  type PolicySnapshotExtra,
} from "./bot-snapshot";
import {
  assertValidProviderEndpoint,
  BotStoreError,
  type CapabilityInput,
  type ConnectionInput,
  findEphemeralHierarchyViolation,
  type GuardInput,
  isEstopFlagActive,
  runInImmediateTx,
  runInReadTx,
} from "./bot-validation";

export {
  type AuthorizeActionResult,
  BotStoreError,
  type CapabilityInput,
  type ConnectionInput,
  type ConsumeApprovalResult,
  type CreateApprovalInput,
  type GuardAllowanceConsumeResult,
  type GuardInput,
  type PolicySnapshotExtra,
  runInImmediateTx,
  runInReadTx,
};

export const DEFAULT_SPECIALIST_SOFT_CAP = 7;
export const DEFAULT_SPECIALIST_HARD_CAP = 12;
export const DEFAULT_EPHEMERAL_MAX_CONCURRENT = 4;
export const DEFAULT_EPHEMERAL_TTL_MS = 24 * 60 * 60 * 1000;
export const CAPABILITY_OVERLAP_THRESHOLD = 0.8;

export interface BotStoreOptions {
  readonly specialistSoftCap?: number;
  readonly specialistHardCap?: number;
  readonly ephemeralMaxConcurrent?: number;
  readonly allowedEndpointHosts?: readonly string[];
  readonly skipSchemaInit?: boolean;
  readonly now?: () => number;
}

export interface CreateBotInput {
  readonly botId?: string;
  readonly slug: string;
  readonly displayName: string;
  readonly kind: BotKind;
  readonly role: string;
  readonly soulSha256: string;
  readonly autonomyLevel?: AutonomyLevel;
  readonly execTier?: ExecTier;
  readonly bindingId?: string | null;
  readonly parentBotId?: string | null;
  readonly expiresAt?: number | null;
  readonly capabilities?: readonly CapabilityInput[];
  readonly guards?: readonly GuardInput[];
}

export interface CreateBotWarning {
  readonly code: "specialist_soft_cap_reached" | "capability_overlap_suggest_skill_or_ephemeral";
  readonly message: string;
  readonly overlappingBotIds?: readonly string[];
}

export interface CreateBotResult {
  readonly bot: BotRecord;
  readonly warnings: readonly CreateBotWarning[];
}

export interface UpdatePermissionsInput {
  readonly autonomyLevel?: AutonomyLevel;
  readonly capabilities?: readonly CapabilityInput[];
  readonly guards?: readonly GuardInput[];
  readonly connections?: readonly ConnectionInput[];
}

export interface ProviderBindingRow {
  readonly binding_id: string;
  readonly harness: string;
  readonly model: string;
  readonly auth_mode: string;
  readonly vault_ref: string | null;
  readonly endpoint: string | null;
  readonly adapter: string | null;
}

export type ProviderBindingRecord = ProviderBinding;

export type BotRouteStepSlot = "bot_turn" | "bot_draft" | "bot_polish" | "bot_media";

export interface BotRouteStepRecord {
  readonly botId: string;
  readonly routineKey: string;
  readonly seq: number;
  readonly stepKey: string;
  readonly slot: BotRouteStepSlot;
  readonly bindingId: string;
  readonly requiredCaps: readonly string[];
  readonly paramsJson: string;
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface SetBotRouteStepInput {
  readonly seq: number;
  readonly stepKey: string;
  readonly slot: BotRouteStepSlot;
  readonly bindingId: string;
  readonly requiredCaps?: readonly string[];
  readonly paramsJson?: string;
}

const VALID_BOT_ROUTE_STEP_SLOTS = new Set<string>([
  "bot_turn",
  "bot_draft",
  "bot_polish",
  "bot_media",
]);
const HTTP_TEXT_NO_MCP_HARNESSES = new Set<string>(["openai-compat", "ollama", "lmstudio"]);

function parseRequiredCapsJson(raw: unknown): readonly string[] {
  if (typeof raw !== "string" || raw.trim().length === 0) return [];
  const parsed: unknown = JSON.parse(raw);
  if (!Array.isArray(parsed)) return [];
  return parsed.filter(
    (entry): entry is string => typeof entry === "string" && entry.trim().length > 0,
  );
}

function mapProviderBindingRow(row: SqlRow): ProviderBindingRecord {
  return ProviderBindingSchema.parse({
    bindingId: String(row.binding_id),
    harness: String(row.harness),
    model: String(row.model),
    authMode: String(row.auth_mode),
    vaultRef: row.vault_ref === null || row.vault_ref === undefined ? null : String(row.vault_ref),
    endpoint: row.endpoint === null || row.endpoint === undefined ? null : String(row.endpoint),
    adapter: row.adapter === null || row.adapter === undefined ? null : String(row.adapter),
  });
}

function normalizeStepParamsJson(
  slot: BotRouteStepSlot,
  rawParamsJson: string | undefined,
): { readonly paramsJson: string; readonly mediaParams: BotMediaStepParams | null } {
  const raw = rawParamsJson ?? "{}";
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new BotStoreError(
      "invalid_route_step_params",
      "Route step paramsJson must be valid JSON",
    );
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new BotStoreError(
      "invalid_route_step_params",
      "Route step paramsJson must be a JSON object",
    );
  }
  if (slot === "bot_media") {
    const result = BotMediaStepParamsSchema.safeParse(parsed);
    if (!result.success) {
      throw new BotStoreError(
        "invalid_route_step_params",
        `Invalid bot_media paramsJson: ${result.error.issues.map((i) => i.message).join("; ")}`,
      );
    }
    return { paramsJson: JSON.stringify(result.data), mediaParams: result.data };
  }
  return { paramsJson: JSON.stringify(parsed), mediaParams: null };
}

function assertRouteStepHarnessCompatible(
  slot: string,
  harness: string,
  requiredCaps: readonly string[],
): void {
  const requiresMcp = requiredCaps.some((cap) => cap.toLowerCase() === "mcp");
  if (slot === "bot_media") {
    if (harness !== "http-media") {
      throw new BotStoreError(
        "invalid_route_step_harness",
        `Route step slot 'bot_media' requires 'http-media' harness (got '${harness}')`,
      );
    }
    if (requiresMcp) {
      throw new BotStoreError(
        "mcp_unsupported_for_harness",
        "Route step slot 'bot_media' cannot require 'mcp' capability",
      );
    }
    return;
  }
  if (harness === "http-media") {
    throw new BotStoreError(
      "invalid_route_step_harness",
      `Route step slot '${slot}' cannot use 'http-media' harness`,
    );
  }
  if (HTTP_TEXT_NO_MCP_HARNESSES.has(harness) && requiresMcp) {
    throw new BotStoreError(
      "mcp_unsupported_for_harness",
      `Harness '${harness}' on slot '${slot}' does not support 'mcp' capability`,
    );
  }
}

function assertRouteStepBindingAllowed(
  step: {
    readonly seq: number;
    readonly slot: BotRouteStepSlot;
    readonly requiredCaps: readonly string[];
    readonly mediaParams: BotMediaStepParams | null;
  },
  harness: string,
  maxSeq: number,
): void {
  assertRouteStepHarnessCompatible(step.slot, harness, step.requiredCaps);
  if (step.slot === "bot_media" && step.mediaParams?.kind === "video" && step.seq !== maxSeq) {
    throw new BotStoreError(
      "queued_media_must_be_last_step",
      "Queued video bot_media step must be the last step in the pipeline",
    );
  }
}

export function listProviderVaultRefs(db: DatabaseSync): string[] {
  const hasBindings = Boolean(
    db
      .prepare(
        "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'provider_bindings'",
      )
      .get(),
  );
  if (!hasBindings) return [];
  const rows = db
    .prepare(
      `SELECT DISTINCT vault_ref
         FROM provider_bindings
        WHERE vault_ref IS NOT NULL AND length(trim(vault_ref)) > 0
        ORDER BY vault_ref ASC`,
    )
    .all() as Array<{ readonly vault_ref: string }>;
  return rows.map((row) => String(row.vault_ref));
}

type SqlRow = Record<string, unknown>;

function computeCapabilityOverlap(
  requested: ReadonlySet<string>,
  existing: ReadonlySet<string>,
): number {
  if (requested.size === 0 || existing.size === 0) return 0;
  let shared = 0;
  for (const cap of requested) {
    if (existing.has(cap)) shared += 1;
  }
  const unionSize = requested.size + existing.size - shared;
  const jaccard = unionSize === 0 ? 0 : shared / unionSize;
  return Math.max(jaccard, shared / requested.size);
}

export class BotStore {
  readonly db: DatabaseSync;
  private readonly ownsDb: boolean;
  private readonly specialistSoftCap: number;
  private readonly specialistHardCap: number;
  private readonly ephemeralMaxConcurrent: number;
  private readonly allowedEndpointHosts: readonly string[];
  private readonly now: () => number;

  constructor(dbOrPath: DatabaseSync | string = ":memory:", options: BotStoreOptions = {}) {
    if (typeof dbOrPath === "string") {
      this.db = new DatabaseSync(dbOrPath);
      this.ownsDb = true;
      if (dbOrPath !== ":memory:") {
        this.db.exec("PRAGMA journal_mode = WAL;");
        this.db.exec("PRAGMA synchronous = NORMAL;");
      }
    } else {
      this.db = dbOrPath;
      this.ownsDb = false;
    }
    this.specialistSoftCap = options.specialistSoftCap ?? DEFAULT_SPECIALIST_SOFT_CAP;
    this.specialistHardCap = options.specialistHardCap ?? DEFAULT_SPECIALIST_HARD_CAP;
    this.ephemeralMaxConcurrent =
      options.ephemeralMaxConcurrent ?? DEFAULT_EPHEMERAL_MAX_CONCURRENT;
    this.allowedEndpointHosts = options.allowedEndpointHosts ?? [];
    this.now = options.now ?? (() => Date.now());
    if (!options.skipSchemaInit) {
      initBotCoreSchema(this.db, this.now());
    } else {
      this.db.exec("PRAGMA foreign_keys = ON;");
      this.db.exec("PRAGMA busy_timeout = 5000;");
    }
  }

  close(): void {
    if (this.ownsDb && this.db.isOpen) {
      this.db.close();
    }
  }

  upsertProviderBinding(input: ProviderBinding): ProviderBindingRecord {
    const parsed = ProviderBindingSchema.parse(input);
    const normalizedAdapter = parsed.adapter ?? null;
    assertValidProviderEndpoint(parsed.harness, parsed.endpoint, this.allowedEndpointHosts);
    const nowMs = this.now();
    return runInImmediateTx(this.db, () => {
      const existed = this.db
        .prepare("SELECT binding_id FROM provider_bindings WHERE binding_id = ?")
        .get(parsed.bindingId);
      const hasRouteSteps = Boolean(
        this.db
          .prepare(
            "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_route_steps'",
          )
          .get(),
      );
      if (existed && hasRouteSteps) {
        const referencingSteps = this.db
          .prepare(
            "SELECT DISTINCT slot, required_caps_json FROM bot_route_steps WHERE binding_id = ?",
          )
          .all(parsed.bindingId) as Array<{
          readonly slot: string;
          readonly required_caps_json: unknown;
        }>;
        for (const step of referencingSteps) {
          assertRouteStepHarnessCompatible(
            String(step.slot),
            parsed.harness,
            parseRequiredCapsJson(step.required_caps_json),
          );
        }
      }
      this.db
        .prepare(
          `INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter)
           VALUES (?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(binding_id) DO UPDATE SET
             harness = excluded.harness,
             model = excluded.model,
             auth_mode = excluded.auth_mode,
             vault_ref = excluded.vault_ref,
             endpoint = excluded.endpoint,
             adapter = excluded.adapter`,
        )
        .run(
          parsed.bindingId,
          parsed.harness,
          parsed.model,
          parsed.authMode,
          parsed.vaultRef,
          parsed.endpoint,
          normalizedAdapter,
        );
      if (existed) {
        const affectedBotIds = new Set<string>();
        const affected = this.db
          .prepare("SELECT bot_id FROM bots WHERE binding_id = ? AND state != 'archived'")
          .all(parsed.bindingId) as Array<{ bot_id: string }>;
        for (const row of affected) {
          affectedBotIds.add(row.bot_id);
        }
        if (hasRouteSteps) {
          const stepAffected = this.db
            .prepare(
              `SELECT DISTINCT brs.bot_id
                 FROM bot_route_steps brs
                 JOIN bots b ON b.bot_id = brs.bot_id
                WHERE brs.binding_id = ? AND b.state != 'archived'`,
            )
            .all(parsed.bindingId) as Array<{ bot_id: string }>;
          for (const row of stepAffected) {
            affectedBotIds.add(row.bot_id);
          }
        }
        for (const affectedBotId of affectedBotIds) {
          this.bumpEpochAndVoidApprovals(affectedBotId, nowMs);
        }
      }
      return { ...parsed, adapter: normalizedAdapter };
    });
  }

  getProviderBinding(bindingId: string): ProviderBindingRecord | null {
    const row = this.db
      .prepare("SELECT * FROM provider_bindings WHERE binding_id = ?")
      .get(bindingId) as SqlRow | undefined;
    if (!row) return null;
    return mapProviderBindingRow(row);
  }

  listProviderBindings(): ProviderBindingRecord[] {
    const rows = this.db
      .prepare("SELECT * FROM provider_bindings ORDER BY binding_id ASC")
      .all() as SqlRow[];
    return rows.map(mapProviderBindingRow);
  }

  listProviderVaultRefs(): string[] {
    return listProviderVaultRefs(this.db);
  }

  setBotRouteSteps(
    botId: string,
    steps: readonly SetBotRouteStepInput[],
    routineKey = "",
  ): BotRouteStepRecord[] {
    const normalizedRoutineKey = routineKey.trim();
    const nowMs = this.now();
    const seenSeq = new Set<number>();
    const normalized = steps.map((step) => {
      if (!Number.isInteger(step.seq) || step.seq < 1) {
        throw new BotStoreError("invalid_route_step", "Route step seq must be an integer >= 1");
      }
      if (seenSeq.has(step.seq)) {
        throw new BotStoreError("duplicate_route_step_seq", `Duplicate route step seq ${step.seq}`);
      }
      seenSeq.add(step.seq);
      const stepKey = step.stepKey.trim();
      if (stepKey.length === 0) {
        throw new BotStoreError("invalid_route_step", "Route step stepKey must be non-empty");
      }
      if (!VALID_BOT_ROUTE_STEP_SLOTS.has(step.slot)) {
        throw new BotStoreError(
          "invalid_route_step_slot",
          `Route step slot '${step.slot}' is not allowed for bot_route_steps`,
        );
      }
      const bindingId = step.bindingId.trim();
      if (bindingId.length === 0) {
        throw new BotStoreError("invalid_route_step", "Route step bindingId must be non-empty");
      }
      const requiredCaps = [
        ...new Set((step.requiredCaps ?? []).map((c) => c.trim()).filter((c) => c.length > 0)),
      ];
      const { paramsJson, mediaParams } = normalizeStepParamsJson(step.slot, step.paramsJson);
      return {
        seq: step.seq,
        stepKey,
        slot: step.slot,
        bindingId,
        requiredCaps,
        paramsJson,
        mediaParams,
      };
    });
    const maxSeq = normalized.reduce((acc, step) => Math.max(acc, step.seq), 0);

    return runInImmediateTx(this.db, () => {
      const existing = loadBotRecord(this.db, botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      for (const step of normalized) {
        const binding = this.db
          .prepare("SELECT binding_id, harness FROM provider_bindings WHERE binding_id = ?")
          .get(step.bindingId) as
          | { readonly binding_id: string; readonly harness: string }
          | undefined;
        if (!binding) {
          throw new BotStoreError(
            "binding_not_found",
            `Provider binding '${step.bindingId}' not found`,
          );
        }
        assertRouteStepBindingAllowed(step, binding.harness, maxSeq);
      }
      this.db
        .prepare("DELETE FROM bot_route_steps WHERE bot_id = ? AND routine_key = ?")
        .run(botId, normalizedRoutineKey);
      for (const step of normalized) {
        this.db
          .prepare(
            `INSERT INTO bot_route_steps (
               bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, params_json, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
          )
          .run(
            botId,
            normalizedRoutineKey,
            step.seq,
            step.stepKey,
            step.slot,
            step.bindingId,
            JSON.stringify(step.requiredCaps),
            step.paramsJson,
            nowMs,
            nowMs,
          );
      }
      this.bumpEpochAndVoidApprovals(botId, nowMs);
      return this.listBotRouteSteps(botId, normalizedRoutineKey);
    });
  }

  deleteBotRouteSteps(botId: string, routineKey = ""): number {
    const normalizedRoutineKey = routineKey.trim();
    const nowMs = this.now();
    return runInImmediateTx(this.db, () => {
      const existing = loadBotRecord(this.db, botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      const res = this.db
        .prepare("DELETE FROM bot_route_steps WHERE bot_id = ? AND routine_key = ?")
        .run(botId, normalizedRoutineKey);
      const removed = Number(res.changes);
      if (removed > 0) {
        this.bumpEpochAndVoidApprovals(botId, nowMs);
      }
      return removed;
    });
  }

  listBotRouteSteps(botId: string, routineKey = ""): BotRouteStepRecord[] {
    const hasRouteSteps = Boolean(
      this.db
        .prepare(
          "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_route_steps'",
        )
        .get(),
    );
    if (!hasRouteSteps) return [];
    const normalizedRoutineKey = routineKey.trim();
    const rows = this.db
      .prepare(
        `SELECT bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, params_json, created_at, updated_at
           FROM bot_route_steps
          WHERE bot_id = ? AND routine_key = ?
          ORDER BY seq ASC`,
      )
      .all(botId, normalizedRoutineKey) as SqlRow[];
    return rows.map((row) => ({
      botId: String(row.bot_id),
      routineKey: String(row.routine_key),
      seq: Number(row.seq),
      stepKey: String(row.step_key),
      slot: String(row.slot) as BotRouteStepSlot,
      bindingId: String(row.binding_id),
      requiredCaps: parseRequiredCapsJson(row.required_caps_json),
      paramsJson: typeof row.params_json === "string" ? row.params_json : "{}",
      createdAt: Number(row.created_at),
      updatedAt: Number(row.updated_at),
    }));
  }

  resolveBotRouteSteps(botId: string, routineKey?: string): BotRouteStepRecord[] {
    const normalized = routineKey?.trim() ?? "";
    if (normalized.length > 0) {
      const specific = this.listBotRouteSteps(botId, normalized);
      if (specific.length > 0) return specific;
    }
    return this.listBotRouteSteps(botId, "");
  }

  private validateEphemeralCreation(
    parentBotId: string,
    expiresAt: number,
    nowMs: number,
    autonomyLevel: AutonomyLevel,
    capabilities: readonly CapabilityInput[],
    guards: readonly GuardInput[],
  ): void {
    if (expiresAt <= nowMs || expiresAt > nowMs + DEFAULT_EPHEMERAL_TTL_MS) {
      throw new BotStoreError(
        "invalid_ephemeral_ttl",
        "Ephemeral expiresAt must be in (now, now + 24h]",
      );
    }
    this.archiveExpiredEphemeralInternal(nowMs);
    const parent = loadBotRecord(this.db, parentBotId);
    if (parent?.state !== "active" || parent.kind === "ephemeral") {
      throw new BotStoreError(
        "invalid_parent_bot",
        `Parent bot '${parentBotId}' must be an active primary or specialist bot`,
      );
    }
    const ephCount = this.db
      .prepare("SELECT COUNT(*) AS c FROM bots WHERE kind = 'ephemeral' AND state != 'archived'")
      .get() as { c: number };
    if (ephCount.c >= this.ephemeralMaxConcurrent) {
      throw new BotStoreError(
        "ephemeral_cap_exceeded",
        `Concurrent ephemeral cap (${this.ephemeralMaxConcurrent}) exceeded`,
      );
    }
    const violation = findEphemeralHierarchyViolation({
      parentLevel: parent.autonomyLevel,
      childLevel: autonomyLevel,
      parentCaps: loadBotCapabilities(this.db, parentBotId),
      childCaps: capabilities,
      parentGuards: loadBotGuards(this.db, parentBotId),
      childGuards: guards,
    });
    if (violation !== null) {
      throw new BotStoreError(violation.code, violation.message);
    }
  }

  private findOverlappingBots(requestedCaps: readonly CapabilityInput[]): string[] {
    const requestedSet = new Set(requestedCaps.map((c) => c.capability));
    if (requestedSet.size === 0) return [];
    const rows = this.db
      .prepare(
        `SELECT bc.bot_id, bc.capability
           FROM bot_capabilities bc
           JOIN bots b ON b.bot_id = bc.bot_id
          WHERE b.state != 'archived'
          ORDER BY bc.bot_id ASC`,
      )
      .all() as Array<{ bot_id: string; capability: string }>;
    const capsByBot = new Map<string, Set<string>>();
    for (const row of rows) {
      let set = capsByBot.get(row.bot_id);
      if (!set) {
        set = new Set<string>();
        capsByBot.set(row.bot_id, set);
      }
      set.add(row.capability);
    }
    const overlapping: string[] = [];
    for (const [existingId, existingSet] of capsByBot) {
      if (computeCapabilityOverlap(requestedSet, existingSet) >= CAPABILITY_OVERLAP_THRESHOLD) {
        overlapping.push(existingId);
      }
    }
    return overlapping;
  }

  createBot(input: CreateBotInput): CreateBotResult {
    const kind = BotKindSchema.parse(input.kind);
    const slug = BotSlugSchema.parse(input.slug);
    const soulSha256 = Sha256HexSchema.parse(input.soulSha256);
    const autonomyLevel = AutonomyLevelSchema.parse(input.autonomyLevel ?? 0);
    const execTier = ExecTierSchema.parse(input.execTier ?? 1);
    const nowMs = this.now();
    const botId = input.botId ?? `bot_${randomUUID().replaceAll("-", "")}`;
    const parentBotId = kind === "ephemeral" ? (input.parentBotId ?? null) : null;
    const expiresAt =
      kind === "ephemeral" ? (input.expiresAt ?? nowMs + DEFAULT_EPHEMERAL_TTL_MS) : null;

    if (kind === "ephemeral" && (!parentBotId || expiresAt === null)) {
      throw new BotStoreError("ephemeral_requires_parent", "Ephemeral bots require parentBotId");
    }

    const parsedCaps = (input.capabilities ?? []).map((cap) =>
      BotCapabilitySchema.parse({ botId, ...cap }),
    );
    const parsedGuards = (input.guards ?? []).map((g) => BotGuardSchema.parse({ botId, ...g }));

    return runInImmediateTx(this.db, () => {
      const warnings: CreateBotWarning[] = [];
      const bindingId = input.bindingId ?? null;
      if (bindingId !== null) {
        const binding = this.db
          .prepare("SELECT binding_id FROM provider_bindings WHERE binding_id = ?")
          .get(bindingId);
        if (!binding) {
          throw new BotStoreError("binding_not_found", `Provider binding '${bindingId}' not found`);
        }
      }

      if (kind === "specialist") {
        const countRow = this.db
          .prepare(
            "SELECT COUNT(*) AS c FROM bots WHERE kind = 'specialist' AND state != 'archived'",
          )
          .get() as { c: number };
        if (countRow.c >= this.specialistHardCap) {
          throw new BotStoreError(
            "specialist_hard_cap_exceeded",
            `Specialist bot cap (${this.specialistHardCap}) exceeded`,
          );
        }
        if (countRow.c + 1 >= this.specialistSoftCap) {
          warnings.push({
            code: "specialist_soft_cap_reached",
            message: `Active specialists (${countRow.c + 1}) reached soft cap (${this.specialistSoftCap})`,
          });
        }
        const overlapping = this.findOverlappingBots(parsedCaps);
        if (overlapping.length > 0) {
          warnings.push({
            code: "capability_overlap_suggest_skill_or_ephemeral",
            message:
              "New specialist overlaps >=80% capabilities with existing bot(s); consider adding a Skill or ephemeral session",
            overlappingBotIds: overlapping,
          });
        }
      }

      if (kind === "ephemeral" && parentBotId && expiresAt !== null) {
        this.validateEphemeralCreation(
          parentBotId,
          expiresAt,
          nowMs,
          autonomyLevel,
          parsedCaps,
          parsedGuards,
        );
      }

      const initialState: BotState = isEstopFlagActive(this.db) ? "estopped" : "active";
      try {
        this.db
          .prepare(
            `INSERT INTO bots (
               bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level,
               exec_tier, binding_id, policy_epoch, state, parent_bot_id, expires_at, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?, ?, ?)`,
          )
          .run(
            botId,
            slug,
            input.displayName,
            kind,
            input.role,
            soulSha256,
            autonomyLevel,
            execTier,
            bindingId,
            initialState,
            parentBotId,
            expiresAt,
            nowMs,
            nowMs,
          );
      } catch (error) {
        const msg = error instanceof Error ? error.message : String(error);
        if (msg.includes("UNIQUE constraint failed: bots.kind")) {
          throw new BotStoreError(
            "primary_bot_already_exists",
            "Only one non-archived primary bot may exist",
          );
        }
        throw error;
      }

      for (const cap of parsedCaps) {
        this.db
          .prepare("INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)")
          .run(cap.botId, cap.capability, cap.scopeJson);
      }
      for (const guard of parsedGuards) {
        this.db
          .prepare(
            `INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz)
             VALUES (?, ?, ?, ?, ?, ?)`,
          )
          .run(
            guard.botId,
            guard.guard,
            guard.mode,
            guard.dailyCap,
            guard.perActionCapMinor,
            guard.tz,
          );
      }

      const row = this.db.prepare("SELECT * FROM bots WHERE bot_id = ?").get(botId) as SqlRow;
      return { bot: mapBotRow(row), warnings };
    });
  }

  getBot(botId: string): BotRecord | null {
    return loadBotRecord(this.db, botId);
  }

  listBots(includeArchived = false): BotRecord[] {
    const rows = (
      includeArchived
        ? this.db.prepare("SELECT * FROM bots ORDER BY created_at ASC, bot_id ASC").all()
        : this.db
            .prepare(
              "SELECT * FROM bots WHERE state != 'archived' ORDER BY created_at ASC, bot_id ASC",
            )
            .all()
    ) as SqlRow[];
    return rows.map(mapBotRow);
  }

  private archiveExpiredEphemeralInternal(nowMs: number): number {
    const res = this.db
      .prepare(
        `UPDATE bots SET state = 'archived', policy_epoch = policy_epoch + 1, updated_at = ?
         WHERE kind = 'ephemeral' AND state != 'archived' AND expires_at <= ?`,
      )
      .run(nowMs, nowMs);
    this.db
      .prepare(
        `UPDATE bot_approvals SET status = 'void'
          WHERE status IN ('pending', 'approved')
            AND bot_id IN (SELECT bot_id FROM bots WHERE state = 'archived')`,
      )
      .run();
    return Number(res.changes);
  }

  archiveExpiredEphemeralBots(): number {
    return runInImmediateTx(this.db, () => this.archiveExpiredEphemeralInternal(this.now()));
  }

  private archiveBotInternal(botId: string, nowMs: number): void {
    this.db
      .prepare(
        `UPDATE bots
            SET state = 'archived', policy_epoch = policy_epoch + 1, updated_at = ?
          WHERE bot_id = ?`,
      )
      .run(nowMs, botId);
    this.db
      .prepare(
        "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ? AND status IN ('pending', 'approved')",
      )
      .run(botId);
  }

  archiveBot(botId: string): BotRecord {
    const nowMs = this.now();
    return runInImmediateTx(this.db, () => {
      const existing = loadBotRecord(this.db, botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      this.archiveBotInternal(botId, nowMs);
      const children = this.db
        .prepare("SELECT bot_id FROM bots WHERE parent_bot_id = ? AND state != 'archived'")
        .all(botId) as Array<{ bot_id: string }>;
      for (const child of children) {
        this.archiveBotInternal(child.bot_id, nowMs);
      }
      const updated = loadBotRecord(this.db, botId);
      if (!updated) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      return updated;
    });
  }

  private bumpEpochAndVoidApprovals(botId: string, nowMs: number): void {
    this.db
      .prepare("UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ? WHERE bot_id = ?")
      .run(nowMs, botId);
    this.db
      .prepare(
        "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ? AND status IN ('pending', 'approved')",
      )
      .run(botId);
  }

  private propagateParentRestrictions(parent: BotRecord, nowMs: number): void {
    const children = (
      this.db
        .prepare("SELECT * FROM bots WHERE parent_bot_id = ? AND state != 'archived'")
        .all(parent.botId) as SqlRow[]
    ).map(mapBotRow);
    if (children.length === 0) return;
    const parentCaps = loadBotCapabilities(this.db, parent.botId);
    const parentGuards = loadBotGuards(this.db, parent.botId);
    const parentConnections = loadBotConnections(this.db, parent.botId);
    for (const child of children) {
      const violation = findEphemeralHierarchyViolation({
        parentLevel: parent.autonomyLevel,
        childLevel: child.autonomyLevel,
        parentCaps,
        childCaps: loadBotCapabilities(this.db, child.botId),
        parentGuards,
        childGuards: loadBotGuards(this.db, child.botId),
        parentConnections,
        childConnections: loadBotConnections(this.db, child.botId),
      });
      if (violation !== null) {
        this.archiveBotInternal(child.botId, nowMs);
      } else {
        this.bumpEpochAndVoidApprovals(child.botId, nowMs);
      }
    }
  }

  updatePermissions(botId: string, patch: UpdatePermissionsInput): BotRecord {
    const nowMs = this.now();
    return runInImmediateTx(this.db, () => {
      const existing = loadBotRecord(this.db, botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);

      const nextLevel =
        patch.autonomyLevel !== undefined
          ? AutonomyLevelSchema.parse(patch.autonomyLevel)
          : existing.autonomyLevel;
      const nextCaps: readonly CapabilityInput[] =
        patch.capabilities !== undefined
          ? patch.capabilities.map((c) => BotCapabilitySchema.parse({ botId, ...c }))
          : loadBotCapabilities(this.db, botId);

      const mergedGuardMap = new Map<string, GuardInput>(
        loadBotGuards(this.db, botId).map((g) => [g.guard, g]),
      );
      for (const g of patch.guards ?? []) {
        const parsed = BotGuardSchema.parse({ botId, ...g });
        mergedGuardMap.set(parsed.guard, parsed);
      }
      const nextGuards = [...mergedGuardMap.values()];

      const mergedConnMap = new Map<string, ConnectionInput>(
        loadBotConnections(this.db, botId).map((c) => [c.connectorId, c]),
      );
      for (const c of patch.connections ?? []) {
        const parsed = BotConnectionSchema.parse({ botId, ...c });
        mergedConnMap.set(parsed.connectorId, parsed);
      }
      const nextConnections = [...mergedConnMap.values()];

      if (existing.kind === "ephemeral" && existing.parentBotId) {
        const parent = loadBotRecord(this.db, existing.parentBotId);
        if (parent?.state !== "active") {
          throw new BotStoreError("invalid_parent_bot", "Ephemeral bot parent is not active");
        }
        const violation = findEphemeralHierarchyViolation({
          parentLevel: parent.autonomyLevel,
          childLevel: nextLevel,
          parentCaps: loadBotCapabilities(this.db, parent.botId),
          childCaps: nextCaps,
          parentGuards: loadBotGuards(this.db, parent.botId),
          childGuards: nextGuards,
          parentConnections: loadBotConnections(this.db, parent.botId),
          childConnections: nextConnections,
        });
        if (violation !== null) {
          throw new BotStoreError(violation.code, violation.message);
        }
      }

      if (patch.autonomyLevel !== undefined) {
        this.db
          .prepare("UPDATE bots SET autonomy_level = ?, updated_at = ? WHERE bot_id = ?")
          .run(nextLevel, nowMs, botId);
      }
      if (patch.capabilities !== undefined) {
        this.db.prepare("DELETE FROM bot_capabilities WHERE bot_id = ?").run(botId);
        for (const cap of nextCaps) {
          this.db
            .prepare(
              "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)",
            )
            .run(botId, cap.capability, cap.scopeJson);
        }
      }
      for (const g of patch.guards ?? []) {
        const parsed = BotGuardSchema.parse({ botId, ...g });
        this.db
          .prepare(
            `INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(bot_id, guard) DO UPDATE SET
               mode = excluded.mode,
               daily_cap = excluded.daily_cap,
               per_action_cap_minor = excluded.per_action_cap_minor,
               tz = excluded.tz`,
          )
          .run(
            parsed.botId,
            parsed.guard,
            parsed.mode,
            parsed.dailyCap,
            parsed.perActionCapMinor,
            parsed.tz,
          );
      }
      for (const conn of patch.connections ?? []) {
        const parsed = BotConnectionSchema.parse({ botId, ...conn });
        const prev = this.db
          .prepare(
            "SELECT tool_manifest_sha256 FROM bot_connections WHERE bot_id = ? AND connector_id = ?",
          )
          .get(botId, parsed.connectorId) as { tool_manifest_sha256: string } | undefined;
        const manifestChanged =
          prev !== undefined && prev.tool_manifest_sha256 !== parsed.toolManifestSha256;
        const verifiedReadOnly = manifestChanged ? 0 : parsed.verifiedReadOnly ? 1 : 0;
        this.db
          .prepare(
            `INSERT INTO bot_connections (bot_id, connector_id, tool_manifest_sha256, verified_read_only, vault_ref)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(bot_id, connector_id) DO UPDATE SET
               tool_manifest_sha256 = excluded.tool_manifest_sha256,
               verified_read_only = excluded.verified_read_only,
               vault_ref = excluded.vault_ref`,
          )
          .run(
            parsed.botId,
            parsed.connectorId,
            parsed.toolManifestSha256,
            verifiedReadOnly,
            parsed.vaultRef,
          );
      }

      this.bumpEpochAndVoidApprovals(botId, nowMs);
      const updated = loadBotRecord(this.db, botId);
      if (!updated) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      if (updated.kind !== "ephemeral") {
        this.propagateParentRestrictions(updated, nowMs);
      }
      return updated;
    });
  }

  pinSkill(input: Omit<BotSkill, "pinnedAt"> & { readonly pinnedAt?: number }): BotSkill {
    const nowMs = this.now();
    const parsed = BotSkillSchema.parse({ ...input, pinnedAt: input.pinnedAt ?? nowMs });
    return runInImmediateTx(this.db, () => {
      this.db
        .prepare(
          `INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at)
           VALUES (?, ?, ?, ?, ?, ?)
           ON CONFLICT(bot_id, skill_id) DO UPDATE SET
             git_commit = excluded.git_commit,
             tree_sha256 = excluded.tree_sha256,
             pinned_by = excluded.pinned_by,
             pinned_at = excluded.pinned_at`,
        )
        .run(
          parsed.botId,
          parsed.skillId,
          parsed.gitCommit,
          parsed.treeSha256,
          parsed.pinnedBy,
          parsed.pinnedAt,
        );
      this.bumpEpochAndVoidApprovals(parsed.botId, nowMs);
      return parsed;
    });
  }

  listSkills(botId: string): BotSkill[] {
    const rows = this.db
      .prepare("SELECT * FROM bot_skills WHERE bot_id = ? ORDER BY skill_id ASC")
      .all(botId) as SqlRow[];
    return rows.map((row) =>
      BotSkillSchema.parse({
        botId: String(row.bot_id),
        skillId: String(row.skill_id),
        gitCommit: String(row.git_commit),
        treeSha256: String(row.tree_sha256),
        pinnedBy: String(row.pinned_by),
        pinnedAt: Number(row.pinned_at),
      }),
    );
  }

  consumeGuardAllowance(botId: string, guard: string): GuardAllowanceConsumeResult {
    return consumeGuardAllowanceRecord(this.db, botId, guard, this.now());
  }

  authorizeAction(
    action: ActionDescriptor,
    extra: PolicySnapshotExtra = {},
  ): AuthorizeActionResult {
    const nowMs = this.now();
    return authorizeActionAtomic(
      this.db,
      (targetBotId, txNowMs) => buildPolicySnapshotInTx(this.db, targetBotId, txNowMs, extra),
      action,
      nowMs,
    );
  }

  createApprovalRequest(input: CreateApprovalInput): BotApproval {
    return createApprovalRequestRecord(this.db, input, this.now());
  }

  approveRequest(
    approvalId: string,
    opts: {
      readonly approvedBy: string;
      readonly channel: ApprovalChannel;
      readonly paired?: boolean;
      readonly biometricVerified?: boolean;
    },
  ): BotApproval | null {
    return approveRequestRecord(this.db, approvalId, { ...opts, nowMs: this.now() });
  }

  consumeApproval(input: {
    readonly approvalId: string;
    readonly botId: string;
    readonly runId: string;
    readonly actionClass: ApprovalActionClass | string;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
  }): ConsumeApprovalResult {
    return consumeApprovalRecord(this.db, { ...input, nowMs: this.now() });
  }

  expireStaleApprovals(): number {
    return expireStaleApprovalsRecord(this.db, this.now());
  }

  getApproval(approvalId: string): BotApproval | null {
    const row = this.db
      .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
      .get(approvalId) as SqlRow | undefined;
    return row ? mapApprovalRow(row) : null;
  }

  isEstopActive(): boolean {
    return isEstopFlagActive(this.db);
  }

  triggerEstop(): { readonly voidedApprovals: number; readonly estoppedBots: number } {
    const nowMs = this.now();
    return runInImmediateTx(this.db, () => {
      this.db
        .prepare(
          `INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)
           ON CONFLICT(key) DO UPDATE SET value = '1', updated_at = excluded.updated_at`,
        )
        .run(nowMs);
      const botsRes = this.db
        .prepare(
          `UPDATE bots
              SET policy_epoch = policy_epoch + 1,
                  state = 'estopped',
                  updated_at = ?
            WHERE state != 'archived'`,
        )
        .run(nowMs);
      const aprRes = this.db
        .prepare("UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')")
        .run();
      return {
        voidedApprovals: Number(aprRes.changes),
        estoppedBots: Number(botsRes.changes),
      };
    });
  }

  clearEstop(opts: { readonly clearedBy: string; readonly channel: EstopClearChannel }): void {
    const channel = EstopClearChannelSchema.parse(opts.channel);
    if (opts.clearedBy.trim().length === 0) {
      throw new BotStoreError("invalid_estop_clear_actor", "clearedBy is required to clear estop");
    }
    const nowMs = this.now();
    runInImmediateTx(this.db, () => {
      this.db
        .prepare(
          `INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', ?)
           ON CONFLICT(key) DO UPDATE SET value = '0', updated_at = excluded.updated_at`,
        )
        .run(nowMs);
      this.db
        .prepare(
          `INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_last_cleared', ?, ?)
           ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
        )
        .run(`${channel}:${opts.clearedBy}`, nowMs);
      this.db
        .prepare("UPDATE bots SET state = 'paused', updated_at = ? WHERE state = 'estopped'")
        .run(nowMs);
    });
  }

  buildPolicySnapshot(botId: string, extra: PolicySnapshotExtra = {}): PolicySnapshot {
    return buildPolicySnapshotRecord(this.db, botId, this.now(), extra);
  }
}
