import { randomUUID } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import type { ActionDescriptor } from "../../../../../packages/contracts/src/bots";
import {
  type ApprovalChannel,
  type AutonomyLevel,
  AutonomyLevelSchema,
  type BotApproval,
  type BotCapability,
  BotCapabilitySchema,
  type BotConnection,
  BotConnectionSchema,
  type BotGuard,
  BotGuardSchema,
  type BotKind,
  BotKindSchema,
  type BotRecord,
  BotRecordSchema,
  type BotSkill,
  BotSkillSchema,
  BotSlugSchema,
  type BotState,
  type CredentialGrant,
  type EstopClearChannel,
  EstopClearChannelSchema,
  type ExecTier,
  ExecTierSchema,
  type PolicySnapshot,
  type ProviderBinding,
  ProviderBindingSchema,
  type RegisteredTool,
  Sha256HexSchema,
} from "../../../../../packages/contracts/src/bots";
import type { PolicyFaults } from "../policy/policy-engine";
import {
  type ApprovalStoreFaults,
  approveRequestRecord,
  type ConsumeApprovalResult,
  type CreateApprovalInput,
  consumeApprovalRecord,
  createApprovalRequestRecord,
  expireStaleApprovalsInTx,
  mapApprovalRow,
} from "./bot-approvals-store";
import {
  type AuthorizeActionResult,
  authorizeActionAtomic,
  consumeGuardAllowanceRecord,
  type GuardAllowanceConsumeResult,
  type GuardLedgerFaults,
} from "./bot-guard-ledger";
import { initBotCoreSchema } from "./bot-schema";
import {
  assertValidProviderEndpoint,
  BotStoreError,
  type CapabilityInput,
  findEphemeralHierarchyViolation,
  formatDayKeyInTimeZone,
  type GuardInput,
  runInImmediateTx,
  runInReadTx,
} from "./bot-validation";

export {
  type ApprovalStoreFaults,
  type AuthorizeActionResult,
  BotStoreError,
  type CapabilityInput,
  type ConsumeApprovalResult,
  type CreateApprovalInput,
  type GuardAllowanceConsumeResult,
  type GuardInput,
  type GuardLedgerFaults,
};

export const DEFAULT_SPECIALIST_SOFT_CAP = 7;
export const DEFAULT_SPECIALIST_HARD_CAP = 12;
export const DEFAULT_EPHEMERAL_MAX_CONCURRENT = 4;
export const DEFAULT_EPHEMERAL_TTL_MS = 24 * 60 * 60 * 1000;
export const CAPABILITY_OVERLAP_THRESHOLD = 0.8;

export type BotStoreTestFaults = PolicyFaults & ApprovalStoreFaults & GuardLedgerFaults;

export interface BotStoreOptions {
  readonly specialistSoftCap?: number;
  readonly specialistHardCap?: number;
  readonly ephemeralMaxConcurrent?: number;
  readonly allowedEndpointHosts?: readonly string[];
  readonly now?: () => number;
  readonly testFaults?: BotStoreTestFaults;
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
  readonly bindingId: string;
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
  readonly connections?: readonly Omit<BotConnection, "botId">[];
}

export interface PolicySnapshotExtra {
  readonly nowMs?: number;
  readonly chainAuthorityCeiling?: AutonomyLevel;
  readonly knownRecipients?: readonly string[];
  readonly scopedWriteExternalTargets?: readonly string[];
  readonly allowedRepos?: readonly string[];
  readonly credentialGrants?: readonly CredentialGrant[];
  readonly registeredTools?: readonly RegisteredTool[];
}

type SqlRow = Record<string, unknown>;

function mapBotRow(row: SqlRow): BotRecord {
  return BotRecordSchema.parse({
    botId: String(row.bot_id),
    slug: String(row.slug),
    displayName: String(row.display_name),
    kind: String(row.kind),
    role: String(row.role),
    soulSha256: String(row.soul_sha256),
    autonomyLevel: Number(row.autonomy_level),
    execTier: Number(row.exec_tier),
    bindingId: String(row.binding_id),
    policyEpoch: Number(row.policy_epoch),
    state: String(row.state),
    parentBotId: row.parent_bot_id === null ? null : String(row.parent_bot_id),
    expiresAt: row.expires_at === null ? null : Number(row.expires_at),
    createdAt: Number(row.created_at),
    updatedAt: Number(row.updated_at),
  });
}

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
  const containment = shared / requested.size;
  return Math.max(jaccard, containment);
}

export class BotStore {
  readonly db: DatabaseSync;
  private readonly ownsDb: boolean;
  private readonly specialistSoftCap: number;
  private readonly specialistHardCap: number;
  private readonly ephemeralMaxConcurrent: number;
  private readonly allowedEndpointHosts: readonly string[];
  private readonly now: () => number;
  private readonly testFaults?: BotStoreTestFaults;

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
    this.testFaults = options.testFaults;
    initBotCoreSchema(this.db, this.now());
  }

  close(): void {
    if (this.ownsDb && this.db.isOpen) {
      this.db.close();
    }
  }

  upsertProviderBinding(input: ProviderBinding): ProviderBinding {
    const parsed = ProviderBindingSchema.parse(input);
    assertValidProviderEndpoint(parsed.harness, parsed.endpoint, this.allowedEndpointHosts);
    this.db
      .prepare(
        `INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(binding_id) DO UPDATE SET
           harness = excluded.harness,
           model = excluded.model,
           auth_mode = excluded.auth_mode,
           vault_ref = excluded.vault_ref,
           endpoint = excluded.endpoint`,
      )
      .run(
        parsed.bindingId,
        parsed.harness,
        parsed.model,
        parsed.authMode,
        parsed.vaultRef,
        parsed.endpoint,
      );
    return parsed;
  }

  getProviderBinding(bindingId: string): ProviderBinding | null {
    const row = this.db
      .prepare("SELECT * FROM provider_bindings WHERE binding_id = ?")
      .get(bindingId) as SqlRow | undefined;
    if (!row) return null;
    return ProviderBindingSchema.parse({
      bindingId: String(row.binding_id),
      harness: String(row.harness),
      model: String(row.model),
      authMode: String(row.auth_mode),
      vaultRef: row.vault_ref === null ? null : String(row.vault_ref),
      endpoint: row.endpoint === null ? null : String(row.endpoint),
    });
  }

  private loadCapabilities(botId: string): BotCapability[] {
    return (
      this.db
        .prepare("SELECT * FROM bot_capabilities WHERE bot_id = ? ORDER BY capability ASC")
        .all(botId) as SqlRow[]
    ).map((r) =>
      BotCapabilitySchema.parse({
        botId: String(r.bot_id),
        capability: String(r.capability),
        scopeJson: String(r.scope_json),
      }),
    );
  }

  private loadGuards(botId: string): BotGuard[] {
    return (
      this.db
        .prepare("SELECT * FROM bot_guards WHERE bot_id = ? ORDER BY guard ASC")
        .all(botId) as SqlRow[]
    ).map((r) =>
      BotGuardSchema.parse({
        botId: String(r.bot_id),
        guard: String(r.guard),
        mode: String(r.mode),
        dailyCap: r.daily_cap === null ? null : Number(r.daily_cap),
        perActionCapMinor: r.per_action_cap_minor === null ? null : Number(r.per_action_cap_minor),
        tz: String(r.tz),
      }),
    );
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
    const parent = this.getBot(parentBotId);
    if (!parent || parent.state === "archived" || parent.kind === "ephemeral") {
      throw new BotStoreError(
        "invalid_parent_bot",
        `Invalid parentBotId '${parentBotId}' for ephemeral bot`,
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
      parentCaps: this.loadCapabilities(parentBotId),
      childCaps: capabilities,
      parentGuards: this.loadGuards(parentBotId),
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
    const autonomyLevel = AutonomyLevelSchema.parse(input.autonomyLevel ?? 0) as AutonomyLevel;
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
      const binding = this.db
        .prepare("SELECT binding_id FROM provider_bindings WHERE binding_id = ?")
        .get(input.bindingId);
      if (!binding) {
        throw new BotStoreError(
          "binding_not_found",
          `Provider binding '${input.bindingId}' not found`,
        );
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

      const initialState: BotState = this.isEstopActive() ? "estopped" : "active";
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
            input.bindingId,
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
    const row = this.db.prepare("SELECT * FROM bots WHERE bot_id = ?").get(botId) as
      | SqlRow
      | undefined;
    return row ? mapBotRow(row) : null;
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

  archiveExpiredEphemeralBots(nowMs = this.now()): number {
    return runInImmediateTx(this.db, () => this.archiveExpiredEphemeralInternal(nowMs));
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

  archiveBot(botId: string, nowMs = this.now()): BotRecord {
    return runInImmediateTx(this.db, () => {
      const existing = this.getBot(botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      this.archiveBotInternal(botId, nowMs);
      const children = this.db
        .prepare("SELECT bot_id FROM bots WHERE parent_bot_id = ? AND state != 'archived'")
        .all(botId) as Array<{ bot_id: string }>;
      for (const child of children) {
        this.archiveBotInternal(child.bot_id, nowMs);
      }
      const updated = this.getBot(botId);
      if (!updated) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      return updated;
    });
  }

  private bumpEpochAndVoidApprovals(botId: string, nowMs: number): number {
    this.db
      .prepare("UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ? WHERE bot_id = ?")
      .run(nowMs, botId);
    this.db
      .prepare(
        "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ? AND status IN ('pending', 'approved')",
      )
      .run(botId);
    const row = this.db.prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?").get(botId) as {
      policy_epoch: number;
    };
    return row.policy_epoch;
  }

  private propagateParentRestrictions(parent: BotRecord, nowMs: number): void {
    const children = (
      this.db
        .prepare("SELECT * FROM bots WHERE parent_bot_id = ? AND state != 'archived'")
        .all(parent.botId) as SqlRow[]
    ).map(mapBotRow);
    if (children.length === 0) return;
    const parentCaps = this.loadCapabilities(parent.botId);
    const parentGuards = this.loadGuards(parent.botId);
    for (const child of children) {
      const violation = findEphemeralHierarchyViolation({
        parentLevel: parent.autonomyLevel,
        childLevel: child.autonomyLevel,
        parentCaps,
        childCaps: this.loadCapabilities(child.botId),
        parentGuards,
        childGuards: this.loadGuards(child.botId),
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
      const existing = this.getBot(botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);

      const nextLevel: AutonomyLevel =
        patch.autonomyLevel !== undefined
          ? (AutonomyLevelSchema.parse(patch.autonomyLevel) as AutonomyLevel)
          : existing.autonomyLevel;
      const nextCaps: readonly CapabilityInput[] =
        patch.capabilities !== undefined
          ? patch.capabilities.map((c) => BotCapabilitySchema.parse({ botId, ...c }))
          : this.loadCapabilities(botId);
      const currentGuards = this.loadGuards(botId);
      const mergedGuardMap = new Map<string, GuardInput>(currentGuards.map((g) => [g.guard, g]));
      if (patch.guards !== undefined) {
        for (const g of patch.guards) {
          const parsed = BotGuardSchema.parse({ botId, ...g });
          mergedGuardMap.set(parsed.guard, parsed);
        }
      }
      const nextGuards = [...mergedGuardMap.values()];

      if (existing.kind === "ephemeral" && existing.parentBotId) {
        const parent = this.getBot(existing.parentBotId);
        if (!parent || parent.state === "archived") {
          throw new BotStoreError("invalid_parent_bot", "Ephemeral bot parent is archived");
        }
        const violation = findEphemeralHierarchyViolation({
          parentLevel: parent.autonomyLevel,
          childLevel: nextLevel,
          parentCaps: this.loadCapabilities(parent.botId),
          childCaps: nextCaps,
          parentGuards: this.loadGuards(parent.botId),
          childGuards: nextGuards,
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

      if (patch.guards !== undefined) {
        for (const g of patch.guards) {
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
      }

      if (patch.connections !== undefined) {
        for (const conn of patch.connections) {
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
      }

      this.bumpEpochAndVoidApprovals(botId, nowMs);
      const updated = this.getBot(botId);
      if (!updated) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
      if (updated.kind !== "ephemeral") {
        this.propagateParentRestrictions(updated, nowMs);
      }
      return updated;
    });
  }

  pinSkill(input: Omit<BotSkill, "pinnedAt"> & { readonly pinnedAt?: number }): BotSkill {
    const parsed = BotSkillSchema.parse({ ...input, pinnedAt: input.pinnedAt ?? this.now() });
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
    return parsed;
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

  consumeGuardAllowance(
    botId: string,
    guard: string,
    nowMs = this.now(),
  ): GuardAllowanceConsumeResult {
    return consumeGuardAllowanceRecord(this.db, botId, guard, nowMs, this.testFaults);
  }

  authorizeAction(
    action: ActionDescriptor,
    extra: PolicySnapshotExtra = {},
  ): AuthorizeActionResult {
    const nowMs = extra.nowMs ?? this.now();
    return authorizeActionAtomic(
      this.db,
      (targetBotId, txNowMs) =>
        this.buildPolicySnapshotInternal(targetBotId, { ...extra, nowMs: txNowMs }),
      action,
      nowMs,
      this.testFaults,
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
      readonly biometricVerified?: boolean;
      readonly tainted?: boolean;
      readonly nowMs?: number;
    },
  ): BotApproval | null {
    return approveRequestRecord(this.db, approvalId, {
      ...opts,
      nowMs: opts.nowMs ?? this.now(),
    });
  }

  consumeApproval(input: {
    readonly approvalId: string;
    readonly botId: string;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly nowMs?: number;
  }): ConsumeApprovalResult {
    return consumeApprovalRecord(
      this.db,
      { ...input, nowMs: input.nowMs ?? this.now() },
      this.testFaults,
    );
  }

  expireStaleApprovals(nowMs = this.now()): number {
    return expireStaleApprovalsInTx(this.db, nowMs);
  }

  getApproval(approvalId: string): BotApproval | null {
    const row = this.db
      .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
      .get(approvalId) as SqlRow | undefined;
    return row ? mapApprovalRow(row) : null;
  }

  isEstopActive(): boolean {
    const row = this.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { value: string }
      | undefined;
    return row?.value === "1";
  }

  triggerEstop(nowMs = this.now()): {
    readonly voidedApprovals: number;
    readonly estoppedBots: number;
  } {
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

  clearEstop(opts: {
    readonly clearedBy: string;
    readonly channel: EstopClearChannel;
    readonly nowMs?: number;
  }): void {
    const channel = EstopClearChannelSchema.parse(opts.channel);
    if (opts.clearedBy.trim().length === 0) {
      throw new BotStoreError("invalid_estop_clear_actor", "clearedBy is required to clear estop");
    }
    const nowMs = opts.nowMs ?? this.now();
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

  private buildPolicySnapshotInternal(botId: string, extra: PolicySnapshotExtra): PolicySnapshot {
    const bot = this.getBot(botId);
    if (!bot) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
    const nowMs = extra.nowMs ?? this.now();
    const capabilities = this.loadCapabilities(botId);
    const connections = (
      this.db
        .prepare("SELECT * FROM bot_connections WHERE bot_id = ? ORDER BY connector_id ASC")
        .all(botId) as SqlRow[]
    ).map((r) =>
      BotConnectionSchema.parse({
        botId: String(r.bot_id),
        connectorId: String(r.connector_id),
        toolManifestSha256: String(r.tool_manifest_sha256),
        verifiedReadOnly: Number(r.verified_read_only) === 1,
        vaultRef: r.vault_ref === null ? null : String(r.vault_ref),
      }),
    );
    const guards = this.loadGuards(botId);
    const guardRemainingByKey: Record<string, number> = {};
    const ledgerStmt = this.db.prepare(
      "SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = ? AND day_key = ?",
    );
    for (const g of guards) {
      if (g.mode === "daily_allowance" && g.dailyCap !== null) {
        const dayKey = formatDayKeyInTimeZone(nowMs, g.tz);
        const row = ledgerStmt.get(botId, g.guard, dayKey) as { used: number } | undefined;
        guardRemainingByKey[g.guard] = Math.max(0, g.dailyCap - (row?.used ?? 0));
      }
    }
    return {
      botId: bot.botId,
      botState: bot.state,
      autonomyLevel: bot.autonomyLevel,
      policyEpoch: bot.policyEpoch,
      estop: this.isEstopActive(),
      chainAuthorityCeiling: extra.chainAuthorityCeiling ?? 0,
      capabilities,
      connections,
      guards,
      guardRemainingByKey,
      knownRecipients: [...(extra.knownRecipients ?? [])],
      scopedWriteExternalTargets: [...(extra.scopedWriteExternalTargets ?? [])],
      allowedRepos: [...(extra.allowedRepos ?? [])],
      credentialGrants: [...(extra.credentialGrants ?? [])],
      registeredTools: [...(extra.registeredTools ?? [])],
    };
  }

  buildPolicySnapshot(botId: string, extra: PolicySnapshotExtra = {}): PolicySnapshot {
    return runInReadTx(this.db, () => this.buildPolicySnapshotInternal(botId, extra));
  }
}
