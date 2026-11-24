import type { DatabaseSync } from "node:sqlite";
import {
  type AutonomyLevel,
  type BotCapability,
  BotCapabilitySchema,
  type BotConnection,
  BotConnectionSchema,
  type BotGuard,
  BotGuardSchema,
  type BotRecord,
  BotRecordSchema,
  type BotState,
  type CredentialGrant,
  type PolicySnapshot,
  type RegisteredTool,
} from "@codeden/contracts/bots";
import {
  BotStoreError,
  formatDayKeyInTimeZone,
  isEphemeralBotExpired,
  isEstopFlagActive,
  runInReadTx,
} from "./bot-validation";

export interface PolicySnapshotExtra {
  readonly chainAuthorityCeiling?: AutonomyLevel;
  readonly knownRecipients?: readonly string[];
  readonly scopedWriteExternalTargets?: readonly string[];
  readonly allowedRepos?: readonly string[];
  readonly credentialGrants?: readonly CredentialGrant[];
  readonly registeredTools?: readonly RegisteredTool[];
}

type SqlRow = Record<string, unknown>;

export function mapBotRow(row: SqlRow): BotRecord {
  return BotRecordSchema.parse({
    botId: String(row.bot_id),
    slug: String(row.slug),
    displayName: String(row.display_name),
    kind: String(row.kind),
    role: String(row.role),
    soulSha256: String(row.soul_sha256),
    autonomyLevel: Number(row.autonomy_level),
    execTier: Number(row.exec_tier),
    bindingId:
      row.binding_id === null || row.binding_id === undefined ? null : String(row.binding_id),
    policyEpoch: Number(row.policy_epoch),
    state: String(row.state),
    parentBotId: row.parent_bot_id === null ? null : String(row.parent_bot_id),
    expiresAt: row.expires_at === null ? null : Number(row.expires_at),
    createdAt: Number(row.created_at),
    updatedAt: Number(row.updated_at),
  });
}

export function loadBotRecord(db: DatabaseSync, botId: string): BotRecord | null {
  const row = db.prepare("SELECT * FROM bots WHERE bot_id = ?").get(botId) as SqlRow | undefined;
  return row ? mapBotRow(row) : null;
}

export function loadBotCapabilities(db: DatabaseSync, botId: string): BotCapability[] {
  return (
    db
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

export function loadBotConnections(db: DatabaseSync, botId: string): BotConnection[] {
  return (
    db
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
}

export function loadBotGuards(db: DatabaseSync, botId: string): BotGuard[] {
  return (
    db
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

export function buildPolicySnapshotInTx(
  db: DatabaseSync,
  botId: string,
  nowMs: number,
  extra: PolicySnapshotExtra = {},
): PolicySnapshot {
  const bot = loadBotRecord(db, botId);
  if (!bot) throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
  const effectiveState: BotState = isEphemeralBotExpired(bot, nowMs) ? "archived" : bot.state;
  const capabilities = loadBotCapabilities(db, botId);
  const connections = loadBotConnections(db, botId);
  const guards = loadBotGuards(db, botId);

  const guardRemainingByKey: Record<string, number> = {};
  const ledgerStmt = db.prepare(
    "SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = ? AND day_key = ?",
  );
  const parentGuardStmt = db.prepare(
    "SELECT mode, daily_cap, tz FROM bot_guards WHERE bot_id = ? AND guard = ?",
  );
  for (const g of guards) {
    if (g.mode === "daily_allowance" && g.dailyCap !== null) {
      const dayKey = formatDayKeyInTimeZone(nowMs, g.tz);
      const row = ledgerStmt.get(botId, g.guard, dayKey) as { used: number } | undefined;
      let remaining = Math.max(0, g.dailyCap - (row?.used ?? 0));
      if (bot.kind === "ephemeral" && bot.parentBotId !== null) {
        const parentGuard = parentGuardStmt.get(bot.parentBotId, g.guard) as
          | { mode: string; daily_cap: number | null; tz: string }
          | undefined;
        if (parentGuard?.mode === "daily_allowance" && parentGuard.daily_cap !== null) {
          const parentDayKey = formatDayKeyInTimeZone(nowMs, parentGuard.tz);
          const parentLedger = ledgerStmt.get(bot.parentBotId, g.guard, parentDayKey) as
            | { used: number }
            | undefined;
          const parentRem = Math.max(0, parentGuard.daily_cap - (parentLedger?.used ?? 0));
          remaining = Math.min(remaining, parentRem);
        }
      }
      guardRemainingByKey[g.guard] = remaining;
    }
  }

  return {
    botId: bot.botId,
    botState: effectiveState,
    autonomyLevel: bot.autonomyLevel,
    policyEpoch: bot.policyEpoch,
    estop: isEstopFlagActive(db),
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

export function buildPolicySnapshotRecord(
  db: DatabaseSync,
  botId: string,
  nowMs: number,
  extra: PolicySnapshotExtra = {},
): PolicySnapshot {
  return runInReadTx(db, () => buildPolicySnapshotInTx(db, botId, nowMs, extra));
}
