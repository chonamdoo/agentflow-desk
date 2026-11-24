import { randomUUID } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import {
  type ActionClass,
  ActionClassSchema,
  type ApprovalChannel,
  ApprovalChannelSchema,
  type AutonomyLevel,
  AutonomyLevelSchema,
  type BotApproval,
  BotApprovalSchema,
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
  type ExecTier,
  ExecTierSchema,
  type PolicySnapshot,
  type ProviderBinding,
  ProviderBindingSchema,
  type RegisteredTool,
  Sha256HexSchema,
} from "../../../../../packages/contracts/src/bots";
import { initBotCoreSchema } from "./bot-schema";

export const DEFAULT_SPECIALIST_SOFT_CAP = 7;
export const DEFAULT_SPECIALIST_HARD_CAP = 12;
export const DEFAULT_EPHEMERAL_MAX_CONCURRENT = 4;
export const DEFAULT_EPHEMERAL_TTL_MS = 24 * 60 * 60 * 1000;
export const CAPABILITY_OVERLAP_THRESHOLD = 0.8;

export class BotStoreError extends Error {
  readonly code: string;
  constructor(code: string, message: string) {
    super(message);
    this.name = "BotStoreError";
    this.code = code;
  }
}

export interface BotStoreOptions {
  readonly specialistSoftCap?: number;
  readonly specialistHardCap?: number;
  readonly ephemeralMaxConcurrent?: number;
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
  readonly bindingId: string;
  readonly parentBotId?: string | null;
  readonly expiresAt?: number | null;
  readonly capabilities?: readonly { readonly capability: string; readonly scopeJson: string }[];
  readonly guards?: readonly Omit<BotGuard, "botId">[];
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
  readonly capabilities?: readonly { readonly capability: string; readonly scopeJson: string }[];
  readonly guards?: readonly Omit<BotGuard, "botId">[];
  readonly connections?: readonly Omit<BotConnection, "botId">[];
}

export interface CreateApprovalInput {
  readonly approvalId?: string;
  readonly botId: string;
  readonly runId: string;
  readonly actionId: string;
  readonly actionClass: ActionClass;
  readonly payloadSha256: string;
  readonly ttlSec: number;
}

export type ConsumeApprovalResult =
  | { readonly consumed: true; readonly approval: BotApproval }
  | {
      readonly consumed: false;
      readonly reason:
        | "estop_active"
        | "bot_not_found"
        | "bot_not_active"
        | "epoch_mismatch"
        | "not_consumable";
    };

export interface GuardAllowanceConsumeResult {
  readonly consumed: boolean;
  readonly used: number;
  readonly remaining: number;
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

function mapApprovalRow(row: SqlRow): BotApproval {
  return BotApprovalSchema.parse({
    approvalId: String(row.approval_id),
    botId: String(row.bot_id),
    runId: String(row.run_id),
    actionId: String(row.action_id),
    actionClass: String(row.action_class),
    payloadSha256: String(row.payload_sha256),
    policyEpoch: Number(row.policy_epoch),
    status: String(row.status),
    createdAt: Number(row.created_at),
    expiresAt: Number(row.expires_at),
    approvedAt: row.approved_at === null ? null : Number(row.approved_at),
    consumedAt: row.consumed_at === null ? null : Number(row.consumed_at),
    approvedBy: row.approved_by === null ? null : String(row.approved_by),
    channel: row.channel === null ? null : String(row.channel),
  });
}

function computeCapabilityOverlap(a: ReadonlySet<string>, b: ReadonlySet<string>): number {
  if (a.size === 0 || b.size === 0) return 0;
  let shared = 0;
  for (const cap of a) {
    if (b.has(cap)) shared += 1;
  }
  const unionSize = a.size + b.size - shared;
  return unionSize === 0 ? 0 : shared / unionSize;
}

export class BotStore {
  readonly db: DatabaseSync;
  private readonly ownsDb: boolean;
  private readonly specialistSoftCap: number;
  private readonly specialistHardCap: number;
  private readonly ephemeralMaxConcurrent: number;
  private readonly now: () => number;

  constructor(dbOrPath: DatabaseSync | string = ":memory:", options: BotStoreOptions = {}) {
    if (typeof dbOrPath === "string") {
      this.db = new DatabaseSync(dbOrPath);
      this.ownsDb = true;
      if (dbOrPath !== ":memory:") {
        this.db.exec("PRAGMA journal_mode = WAL;");
        this.db.exec("PRAGMA synchronous = NORMAL;");
      }
      this.db.exec("PRAGMA busy_timeout = 5000;");
    } else {
      this.db = dbOrPath;
      this.ownsDb = false;
    }
    this.specialistSoftCap = options.specialistSoftCap ?? DEFAULT_SPECIALIST_SOFT_CAP;
    this.specialistHardCap = options.specialistHardCap ?? DEFAULT_SPECIALIST_HARD_CAP;
    this.ephemeralMaxConcurrent =
      options.ephemeralMaxConcurrent ?? DEFAULT_EPHEMERAL_MAX_CONCURRENT;
    this.now = options.now ?? (() => Date.now());
    initBotCoreSchema(this.db, this.now());
  }

  close(): void {
    if (this.ownsDb && this.db.isOpen) {
      this.db.close();
    }
  }

  private runInImmediateTx<T>(fn: () => T): T {
    this.db.exec("BEGIN IMMEDIATE;");
    try {
      const result = fn();
      this.db.exec("COMMIT;");
      return result;
    } catch (error) {
      try {
        this.db.exec("ROLLBACK;");
      } catch {
        void 0;
      }
      throw error;
    }
  }

  upsertProviderBinding(input: ProviderBinding): ProviderBinding {
    const parsed = ProviderBindingSchema.parse(input);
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

    if (kind === "ephemeral" && !parentBotId) {
      throw new BotStoreError("ephemeral_requires_parent", "Ephemeral bots require parentBotId");
    }

    return this.runInImmediateTx(() => {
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
      }

      if (kind === "ephemeral") {
        this.archiveExpiredEphemeralInternal(nowMs);
        const parent = this.db
          .prepare("SELECT bot_id, kind, state FROM bots WHERE bot_id = ?")
          .get(parentBotId) as { bot_id: string; kind: string; state: string } | undefined;
        if (!parent || parent.state === "archived" || parent.kind === "ephemeral") {
          throw new BotStoreError(
            "invalid_parent_bot",
            `Invalid parentBotId '${String(parentBotId)}' for ephemeral bot`,
          );
        }
        const ephCount = this.db
          .prepare(
            "SELECT COUNT(*) AS c FROM bots WHERE kind = 'ephemeral' AND state != 'archived'",
          )
          .get() as { c: number };
        if (ephCount.c >= this.ephemeralMaxConcurrent) {
          throw new BotStoreError(
            "ephemeral_cap_exceeded",
            `Concurrent ephemeral cap (${this.ephemeralMaxConcurrent}) exceeded`,
          );
        }
        const parentCaps = new Set(
          (
            this.db
              .prepare("SELECT capability FROM bot_capabilities WHERE bot_id = ?")
              .all(parentBotId) as Array<{ capability: string }>
          ).map((r) => r.capability),
        );
        for (const cap of input.capabilities ?? []) {
          if (!parentCaps.has(cap.capability)) {
            throw new BotStoreError(
              "ephemeral_capability_exceeds_parent",
              `Ephemeral capability '${cap.capability}' is not granted to parent '${parentBotId}'`,
            );
          }
        }
      }

      const requestedCapSet = new Set((input.capabilities ?? []).map((c) => c.capability));
      if (kind === "specialist" && requestedCapSet.size > 0) {
        const overlapping: string[] = [];
        const existingBots = this.db
          .prepare("SELECT bot_id FROM bots WHERE state != 'archived' ORDER BY bot_id ASC")
          .all() as Array<{ bot_id: string }>;
        for (const existing of existingBots) {
          const existingCaps = new Set(
            (
              this.db
                .prepare("SELECT capability FROM bot_capabilities WHERE bot_id = ?")
                .all(existing.bot_id) as Array<{ capability: string }>
            ).map((r) => r.capability),
          );
          if (
            computeCapabilityOverlap(requestedCapSet, existingCaps) >= CAPABILITY_OVERLAP_THRESHOLD
          ) {
            overlapping.push(existing.bot_id);
          }
        }
        if (overlapping.length > 0) {
          warnings.push({
            code: "capability_overlap_suggest_skill_or_ephemeral",
            message:
              "New specialist overlaps >=80% capabilities with existing bot(s); consider adding a Skill or ephemeral session",
            overlappingBotIds: overlapping,
          });
        }
      }

      const initialState: BotState = this.isEstopActive() ? "estopped" : "active";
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

      for (const cap of input.capabilities ?? []) {
        const parsedCap = BotCapabilitySchema.parse({ botId, ...cap });
        this.db
          .prepare("INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)")
          .run(parsedCap.botId, parsedCap.capability, parsedCap.scopeJson);
      }

      for (const guard of input.guards ?? []) {
        const parsedGuard = BotGuardSchema.parse({ botId, ...guard });
        this.db
          .prepare(
            `INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz)
             VALUES (?, ?, ?, ?, ?, ?)`,
          )
          .run(
            parsedGuard.botId,
            parsedGuard.guard,
            parsedGuard.mode,
            parsedGuard.dailyCap,
            parsedGuard.perActionCapMinor,
            parsedGuard.tz,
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
        `UPDATE bots SET state = 'archived', updated_at = ?
         WHERE kind = 'ephemeral' AND state != 'archived' AND expires_at <= ?`,
      )
      .run(nowMs, nowMs);
    return Number(res.changes);
  }

  archiveExpiredEphemeralBots(nowMs = this.now()): number {
    return this.runInImmediateTx(() => this.archiveExpiredEphemeralInternal(nowMs));
  }

  archiveBot(botId: string, nowMs = this.now()): BotRecord {
    return this.runInImmediateTx(() => {
      const existing = this.getBot(botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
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

  updatePermissions(botId: string, patch: UpdatePermissionsInput): BotRecord {
    const nowMs = this.now();
    return this.runInImmediateTx(() => {
      const existing = this.getBot(botId);
      if (!existing) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);

      if (patch.autonomyLevel !== undefined) {
        const level = AutonomyLevelSchema.parse(patch.autonomyLevel);
        this.db
          .prepare("UPDATE bots SET autonomy_level = ?, updated_at = ? WHERE bot_id = ?")
          .run(level, nowMs, botId);
      }

      if (patch.capabilities !== undefined) {
        this.db.prepare("DELETE FROM bot_capabilities WHERE bot_id = ?").run(botId);
        for (const cap of patch.capabilities) {
          const parsed = BotCapabilitySchema.parse({ botId, ...cap });
          this.db
            .prepare(
              "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)",
            )
            .run(parsed.botId, parsed.capability, parsed.scopeJson);
        }
      }

      if (patch.guards !== undefined) {
        for (const guard of patch.guards) {
          const parsed = BotGuardSchema.parse({ botId, ...guard });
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

  consumeGuardAllowance(botId: string, guard: string, dayKey: string): GuardAllowanceConsumeResult {
    return this.runInImmediateTx(() => {
      const guardRow = this.db
        .prepare("SELECT mode, daily_cap FROM bot_guards WHERE bot_id = ? AND guard = ?")
        .get(botId, guard) as { mode: string; daily_cap: number | null } | undefined;
      if (
        guardRow?.mode !== "daily_allowance" ||
        guardRow.daily_cap === null ||
        guard === "financial" ||
        guard === "destructive"
      ) {
        return { consumed: false, used: 0, remaining: 0 };
      }
      const cap = guardRow.daily_cap;
      this.db
        .prepare(
          "INSERT OR IGNORE INTO bot_guard_ledger (bot_id, guard, day_key, used) VALUES (?, ?, ?, 0)",
        )
        .run(botId, guard, dayKey);
      const upd = this.db
        .prepare(
          `UPDATE bot_guard_ledger
              SET used = used + 1
            WHERE bot_id = ? AND guard = ? AND day_key = ? AND used < ?`,
        )
        .run(botId, guard, dayKey, cap);
      const current = this.db
        .prepare("SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = ? AND day_key = ?")
        .get(botId, guard, dayKey) as { used: number };
      return {
        consumed: Number(upd.changes) === 1,
        used: current.used,
        remaining: Math.max(0, cap - current.used),
      };
    });
  }

  createApprovalRequest(input: CreateApprovalInput): BotApproval {
    const actionClass = ActionClassSchema.parse(input.actionClass);
    const payloadSha256 = Sha256HexSchema.parse(input.payloadSha256);
    if (!Number.isInteger(input.ttlSec) || input.ttlSec <= 0) {
      throw new BotStoreError("invalid_ttl", "Approval ttlSec must be a positive integer");
    }
    const nowMs = this.now();
    const approvalId = input.approvalId ?? `apr_${randomUUID().replaceAll("-", "")}`;
    return this.runInImmediateTx(() => {
      if (this.isEstopActive()) {
        throw new BotStoreError("estop_active", "Cannot create approval while estop is active");
      }
      const bot = this.getBot(input.botId);
      if (!bot) throw new BotStoreError("bot_not_found", `Bot '${input.botId}' not found`);
      const expiresAt = nowMs + input.ttlSec * 1000;
      this.db
        .prepare(
          `INSERT INTO bot_approvals (
             approval_id, bot_id, run_id, action_id, action_class, payload_sha256,
             policy_epoch, status, created_at, expires_at, approved_at, consumed_at, approved_by, channel
           ) VALUES (?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?, NULL, NULL, NULL, NULL)`,
        )
        .run(
          approvalId,
          bot.botId,
          input.runId,
          input.actionId,
          actionClass,
          payloadSha256,
          bot.policyEpoch,
          nowMs,
          expiresAt,
        );
      const row = this.db
        .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
        .get(approvalId) as SqlRow;
      return mapApprovalRow(row);
    });
  }

  approveRequest(
    approvalId: string,
    opts: {
      readonly approvedBy: string;
      readonly channel: ApprovalChannel;
      readonly nowMs?: number;
    },
  ): BotApproval | null {
    const channel = ApprovalChannelSchema.parse(opts.channel);
    const nowMs = opts.nowMs ?? this.now();
    return this.runInImmediateTx(() => {
      if (this.isEstopActive()) return null;
      const existing = this.db
        .prepare("SELECT bot_id, policy_epoch FROM bot_approvals WHERE approval_id = ?")
        .get(approvalId) as { bot_id: string; policy_epoch: number } | undefined;
      if (!existing) return null;
      const bot = this.getBot(existing.bot_id);
      if (!bot || bot.policyEpoch !== existing.policy_epoch) return null;
      const upd = this.db
        .prepare(
          `UPDATE bot_approvals
              SET status = 'approved', approved_at = ?, approved_by = ?, channel = ?
            WHERE approval_id = ? AND status = 'pending' AND policy_epoch = ? AND expires_at > ?`,
        )
        .run(nowMs, opts.approvedBy, channel, approvalId, bot.policyEpoch, nowMs);
      if (Number(upd.changes) !== 1) return null;
      const row = this.db
        .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
        .get(approvalId) as SqlRow;
      return mapApprovalRow(row);
    });
  }

  consumeApproval(input: {
    readonly approvalId: string;
    readonly botId: string;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly nowMs?: number;
  }): ConsumeApprovalResult {
    const payloadSha256 = Sha256HexSchema.parse(input.payloadSha256);
    const nowMs = input.nowMs ?? this.now();
    return this.runInImmediateTx(() => {
      if (this.isEstopActive()) return { consumed: false, reason: "estop_active" };
      const bot = this.getBot(input.botId);
      if (!bot) return { consumed: false, reason: "bot_not_found" };
      if (bot.state !== "active") return { consumed: false, reason: "bot_not_active" };
      if (bot.policyEpoch !== input.policyEpoch) {
        return { consumed: false, reason: "epoch_mismatch" };
      }
      const upd = this.db
        .prepare(
          `UPDATE bot_approvals
              SET status = 'consumed', consumed_at = ?
            WHERE approval_id = ?
              AND bot_id = ?
              AND status = 'approved'
              AND consumed_at IS NULL
              AND payload_sha256 = ?
              AND policy_epoch = ?
              AND expires_at > ?`,
        )
        .run(nowMs, input.approvalId, input.botId, payloadSha256, input.policyEpoch, nowMs);
      if (Number(upd.changes) !== 1) {
        return { consumed: false, reason: "not_consumable" };
      }
      const row = this.db
        .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
        .get(input.approvalId) as SqlRow;
      return { consumed: true, approval: mapApprovalRow(row) };
    });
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
    return this.runInImmediateTx(() => {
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

  clearEstop(nowMs = this.now()): void {
    this.runInImmediateTx(() => {
      this.db
        .prepare(
          `INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', ?)
           ON CONFLICT(key) DO UPDATE SET value = '0', updated_at = excluded.updated_at`,
        )
        .run(nowMs);
      this.db
        .prepare("UPDATE bots SET state = 'paused', updated_at = ? WHERE state = 'estopped'")
        .run(nowMs);
    });
  }

  buildPolicySnapshot(
    botId: string,
    extra: {
      readonly dayKey: string;
      readonly chainAuthorityCeiling?: AutonomyLevel;
      readonly knownRecipients?: readonly string[];
      readonly scopedWriteExternalTargets?: readonly string[];
      readonly allowedRepos?: readonly string[];
      readonly credentialGrants?: readonly CredentialGrant[];
      readonly registeredTools?: readonly RegisteredTool[];
    },
  ): PolicySnapshot {
    const bot = this.getBot(botId);
    if (!bot) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
    const capabilities = (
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
    const guards = (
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
    const ledgerRows = this.db
      .prepare("SELECT guard, used FROM bot_guard_ledger WHERE bot_id = ? AND day_key = ?")
      .all(botId, extra.dayKey) as Array<{ guard: string; used: number }>;
    const usedByGuard = new Map(ledgerRows.map((r) => [r.guard, r.used]));
    const guardRemainingByKey: Record<string, number> = {};
    for (const g of guards) {
      if (g.mode === "daily_allowance" && g.dailyCap !== null) {
        const used = usedByGuard.get(g.guard) ?? 0;
        guardRemainingByKey[g.guard] = Math.max(0, g.dailyCap - used);
      }
    }
    return {
      botId: bot.botId,
      botState: bot.state,
      autonomyLevel: bot.autonomyLevel,
      policyEpoch: bot.policyEpoch,
      estop: this.isEstopActive(),
      chainAuthorityCeiling: extra.chainAuthorityCeiling ?? 3,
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
}
