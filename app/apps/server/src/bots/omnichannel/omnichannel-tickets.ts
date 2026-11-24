import { createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { z } from "zod";

export const GENERAL_TICKET_TTL_SECONDS = 600;
export const HIGH_RISK_TICKET_TTL_SECONDS = 300;
export const MAX_CALLBACK_DATA_BYTES = 64;
const MAX_ISSUED_TICKETS = 4096;
const MAX_CONSUMED_RECORDS = 16_384;
const DEFAULT_MAX_TRACKED_APPROVALS = 4096;
const DEFAULT_MAX_TRACKED_BOTS = 2048;

export const ACTION_TICKET_SCHEMA_STATEMENTS: readonly string[] = [
  `CREATE TABLE IF NOT EXISTS action_ticket_bot_epochs (
    bot_id TEXT PRIMARY KEY,
    policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1)
  );`,
  `CREATE TABLE IF NOT EXISTS action_ticket_approvals (
    approval_id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL CHECK (length(payload_sha256) = 64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
    policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
    risk_class TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending','consumed','void'))
  );`,
  `CREATE INDEX IF NOT EXISTS action_ticket_approvals_bot_status_idx
    ON action_ticket_approvals(bot_id, status);`,
  `CREATE TABLE IF NOT EXISTS action_tickets (
    ticket_id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL,
    approval_id TEXT NOT NULL,
    action TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL CHECK (length(payload_sha256) = 64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
    bot_id TEXT NOT NULL,
    policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
    channel TEXT NOT NULL,
    device_binding TEXT NOT NULL,
    exp INTEGER NOT NULL CHECK (exp > 0),
    nonce TEXT NOT NULL UNIQUE,
    mac TEXT NOT NULL CHECK (length(mac) = 64 AND mac NOT GLOB '*[^0-9a-f]*'),
    status TEXT NOT NULL CHECK (status IN ('pending','consumed','void')),
    consumed_at INTEGER
  );`,
  `CREATE INDEX IF NOT EXISTS action_tickets_bot_status_idx
    ON action_tickets(bot_id, status);`,
];

export function initActionTicketSchema(db: DatabaseSync): void {
  for (const stmt of ACTION_TICKET_SCHEMA_STATEMENTS) {
    db.exec(stmt);
  }
}

export const ActionTicketActionSchema = z.enum([
  "approve",
  "deny",
  "skip",
  "signoff",
  "pause_routine",
  "run_less_often",
]);

export type ActionTicketAction = z.infer<typeof ActionTicketActionSchema>;

export const ActionTicketChannelSchema = z.enum([
  "desktop",
  "mobile",
  "telegram",
  "slack",
  "discord",
]);

export type ActionTicketChannel = z.infer<typeof ActionTicketChannelSchema>;

export const ActionRiskClassSchema = z.enum([
  "read",
  "reversible_l2",
  "send",
  "write_external",
  "signoff",
  "governance",
  "financial",
  "destructive",
  "credential_fill",
  "af_delegate_tainted",
  "permission_change",
  "estop_engage",
  "estop_release",
  "vault_raw",
  "raw_backup",
  "take_control",
]);

export type ActionRiskClass = z.infer<typeof ActionRiskClassSchema>;

const SHA256_HEX_RE = /^[0-9a-f]{64}$/;

export const ActionTicketSchema = z
  .object({
    ticketId: z.string().min(8).max(128),
    cardId: z.string().min(1).max(128),
    approvalId: z.string().min(1).max(128),
    action: ActionTicketActionSchema,
    payloadSha256: z.string().regex(SHA256_HEX_RE),
    botId: z.string().min(1).max(128),
    policyEpoch: z.number().int().min(1),
    channel: ActionTicketChannelSchema,
    deviceBinding: z.string().min(1).max(256),
    exp: z.number().int().positive(),
    nonce: z.string().min(16).max(128),
    mac: z.string().regex(SHA256_HEX_RE),
  })
  .strict();

export type ActionTicket = z.infer<typeof ActionTicketSchema>;

export interface ChannelAuthContext {
  channel: ActionTicketChannel;
  paired: boolean;
  biometricVerified?: boolean;
  action: ActionTicketAction | "estop_engage" | "estop_release";
  riskClass: ActionRiskClass;
}

export interface ChannelAuthDecision {
  allowed: boolean;
  trustLevel: "owner" | "guest";
  code: "allowed" | "unpaired_guest_sender" | "channel_tier_denied" | "biometric_required";
  message: string;
}

const MOBILE_ALWAYS_FORBIDDEN = new Set<ActionRiskClass>([
  "permission_change",
  "vault_raw",
  "raw_backup",
  "take_control",
]);

const MOBILE_BIO_REQUIRED = new Set<ActionRiskClass>(["financial", "destructive", "estop_release"]);

const MESSENGER_FORBIDDEN_RISKS = new Set<ActionRiskClass>([
  "financial",
  "destructive",
  "credential_fill",
  "af_delegate_tainted",
  "permission_change",
  "estop_release",
  "vault_raw",
  "raw_backup",
  "take_control",
]);

const MESSENGER_APPROVABLE_RISKS = new Set<ActionRiskClass>(["read", "reversible_l2"]);

const MESSENGER_SAFE_ACTIONS = new Set<string>([
  "deny",
  "skip",
  "pause_routine",
  "run_less_often",
  "estop_engage",
]);

export function authorizeChannelAction(ctx: ChannelAuthContext): ChannelAuthDecision {
  if (ctx.channel === "desktop") {
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Local desktop operator authorized",
    };
  }
  if (!ctx.paired) {
    return {
      allowed: false,
      trustLevel: "guest",
      code: "unpaired_guest_sender",
      message: "Unpaired sender is treated as untrusted guest data",
    };
  }
  if (ctx.channel === "mobile") {
    if (MOBILE_ALWAYS_FORBIDDEN.has(ctx.riskClass)) {
      return {
        allowed: false,
        trustLevel: "owner",
        code: "channel_tier_denied",
        message: `Mobile channel cannot perform ${ctx.riskClass}`,
      };
    }
    if (
      (MOBILE_BIO_REQUIRED.has(ctx.riskClass) || ctx.action === "estop_release") &&
      ctx.biometricVerified !== true
    ) {
      return {
        allowed: false,
        trustLevel: "owner",
        code: "biometric_required",
        message: `Mobile biometric verification is required for ${ctx.riskClass}`,
      };
    }
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Paired mobile operator authorized",
    };
  }
  if (ctx.action === "estop_engage" || ctx.riskClass === "estop_engage") {
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Messenger estop engagement authorized",
    };
  }
  if (MESSENGER_SAFE_ACTIONS.has(ctx.action)) {
    if (
      ctx.riskClass === "permission_change" ||
      ctx.riskClass === "vault_raw" ||
      ctx.riskClass === "raw_backup"
    ) {
      return {
        allowed: false,
        trustLevel: "owner",
        code: "channel_tier_denied",
        message: `Messenger channel cannot perform ${ctx.riskClass}`,
      };
    }
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Messenger safe control action authorized",
    };
  }
  if (MESSENGER_FORBIDDEN_RISKS.has(ctx.riskClass)) {
    return {
      allowed: false,
      trustLevel: "owner",
      code: "channel_tier_denied",
      message: `Messenger channel cannot approve ${ctx.riskClass}`,
    };
  }
  if (ctx.action === "approve" && MESSENGER_APPROVABLE_RISKS.has(ctx.riskClass)) {
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Messenger approval authorized for reversible L2 or lower risk",
    };
  }
  return {
    allowed: false,
    trustLevel: "owner",
    code: "channel_tier_denied",
    message: `Messenger channel cannot execute ${ctx.action} for ${ctx.riskClass}`,
  };
}

export interface PendingApprovalRecord {
  approvalId: string;
  cardId: string;
  botId: string;
  payloadSha256: string;
  policyEpoch: number;
  riskClass: ActionRiskClass;
  status: "pending" | "consumed" | "void";
}

export interface IssueTicketInput {
  approvalId: string;
  action: ActionTicketAction;
  channel: ActionTicketChannel;
  deviceBinding: string;
  nowSec?: number;
}

export interface ConsumeTicketContext {
  channel: ActionTicketChannel;
  deviceBinding: string;
  paired: boolean;
  biometricVerified?: boolean;
  nowSec?: number;
}

export interface ConsumeTicketResult {
  ok: boolean;
  code:
    | "consumed"
    | "invalid_ticket"
    | "invalid_mac"
    | "ticket_expired"
    | "channel_mismatch"
    | "device_binding_mismatch"
    | "approval_not_found"
    | "approval_not_pending"
    | "ticket_already_used"
    | "payload_sha256_mismatch"
    | "policy_epoch_mismatch"
    | "card_mismatch"
    | "bot_mismatch"
    | "unpaired_guest_sender"
    | "channel_tier_denied"
    | "biometric_required";
  trustLevel?: "owner" | "guest";
  approvalId?: string;
  cardId?: string;
  botId?: string;
  action?: ActionTicketAction;
  message: string;
}

function safeTextEqual(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  if (bufA.length !== bufB.length) return false;
  return timingSafeEqual(bufA, bufB);
}

function computeTicketMac(secretKey: Buffer, fields: Omit<ActionTicket, "mac">): string {
  const canonical = JSON.stringify({
    ticketId: fields.ticketId,
    cardId: fields.cardId,
    approvalId: fields.approvalId,
    action: fields.action,
    payloadSha256: fields.payloadSha256,
    botId: fields.botId,
    policyEpoch: fields.policyEpoch,
    channel: fields.channel,
    deviceBinding: fields.deviceBinding,
    exp: fields.exp,
    nonce: fields.nonce,
  });
  return createHmac("sha256", secretKey).update(canonical, "utf8").digest("hex");
}

export function ticketTtlSecondsForRisk(riskClass: ActionRiskClass): number {
  if (riskClass === "financial" || riskClass === "destructive") {
    return HIGH_RISK_TICKET_TTL_SECONDS;
  }
  return GENERAL_TICKET_TTL_SECONDS;
}

export function buildMessengerCallbackData(ticketId: string): string {
  if (!/^[a-zA-Z0-9_-]{8,48}$/.test(ticketId)) {
    throw new RangeError("Invalid ticketId for messenger callback");
  }
  const encoded = `af_t:${ticketId}`;
  if (Buffer.byteLength(encoded, "utf8") > MAX_CALLBACK_DATA_BYTES) {
    throw new RangeError("Messenger callback exceeds 64 bytes");
  }
  return encoded;
}

export function parseMessengerCallbackData(raw: string): string | null {
  if (!raw.startsWith("af_t:")) return null;
  const ticketId = raw.slice(5);
  return /^[a-zA-Z0-9_-]{8,48}$/.test(ticketId) ? ticketId : null;
}

function addBoundedSet(set: Set<string>, value: string, maxSize: number): void {
  set.add(value);
  while (set.size > maxSize) {
    const oldest = set.values().next().value;
    if (oldest === undefined) break;
    set.delete(oldest);
  }
}

let savepointSeq = 0;

function runImmediateTx<T>(db: DatabaseSync, fn: () => T): T {
  const isNested = (db as DatabaseSync & { isTransaction?: boolean }).isTransaction === true;
  if (isNested) {
    savepointSeq += 1;
    const sp = `af_tkt_sp_${savepointSeq}`;
    db.exec(`SAVEPOINT ${sp}`);
    try {
      const result = fn();
      db.exec(`RELEASE SAVEPOINT ${sp}`);
      return result;
    } catch (error) {
      try {
        db.exec(`ROLLBACK TO SAVEPOINT ${sp}`);
        db.exec(`RELEASE SAVEPOINT ${sp}`);
      } catch {
        undefined;
      }
      throw error;
    }
  }
  db.exec("BEGIN IMMEDIATE");
  try {
    const result = fn();
    db.exec("COMMIT");
    return result;
  } catch (error) {
    try {
      db.exec("ROLLBACK");
    } catch {
      undefined;
    }
    throw error;
  }
}

function hasTable(db: DatabaseSync, tableName: string): boolean {
  const row = db
    .prepare("SELECT 1 AS present FROM sqlite_master WHERE type = 'table' AND name = ?")
    .get(tableName) as { present: number } | undefined;
  return Boolean(row);
}

function readUnifiedBotEpoch(db: DatabaseSync, botId: string): number {
  let epoch = 1;
  const ticketRow = db
    .prepare("SELECT policy_epoch FROM action_ticket_bot_epochs WHERE bot_id = ?")
    .get(botId) as { policy_epoch: number } | undefined;
  if (ticketRow) epoch = Math.max(epoch, Number(ticketRow.policy_epoch));
  if (hasTable(db, "bots")) {
    const botRow = db.prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?").get(botId) as
      | { policy_epoch: number }
      | undefined;
    if (botRow) epoch = Math.max(epoch, Number(botRow.policy_epoch));
  }
  return epoch;
}

function syncUnifiedBotEpoch(db: DatabaseSync, botId: string, nextEpoch: number): void {
  db.prepare(
    `INSERT INTO action_ticket_bot_epochs (bot_id, policy_epoch)
     VALUES (?, ?)
     ON CONFLICT(bot_id) DO UPDATE SET policy_epoch = MAX(policy_epoch, excluded.policy_epoch)`,
  ).run(botId, nextEpoch);
  if (hasTable(db, "bots")) {
    db.prepare("UPDATE bots SET policy_epoch = MAX(policy_epoch, ?) WHERE bot_id = ?").run(
      nextEpoch,
      botId,
    );
  }
}

function validatePositiveLimit(value: number | undefined, fallback: number, name: string): number {
  if (value === undefined) return fallback;
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new RangeError(`${name} must be a positive safe integer`);
  }
  return value;
}

interface SqliteApprovalRow {
  approval_id: string;
  card_id: string;
  bot_id: string;
  payload_sha256: string;
  policy_epoch: number;
  risk_class: ActionRiskClass;
  status: "pending" | "consumed" | "void";
}

interface SqliteTicketRow {
  ticket_id: string;
  card_id: string;
  approval_id: string;
  action: ActionTicketAction;
  payload_sha256: string;
  bot_id: string;
  policy_epoch: number;
  channel: ActionTicketChannel;
  device_binding: string;
  exp: number;
  nonce: string;
  mac: string;
  status: "pending" | "consumed" | "void";
}

export class ActionTicketStore {
  private readonly signingKey: Buffer;
  private readonly nowSec: () => number;
  private readonly db: DatabaseSync | null;
  private readonly maxTrackedApprovals: number;
  private readonly maxTrackedBots: number;
  private readonly approvals = new Map<string, PendingApprovalRecord>();
  private readonly botEpochs = new Map<string, number>();
  private readonly issuedTickets = new Map<string, ActionTicket>();
  private readonly consumedTickets = new Set<string>();
  private readonly consumedNonces = new Set<string>();

  constructor(options: {
    signingKey: Buffer | string;
    nowSec?: () => number;
    db?: DatabaseSync;
    maxTrackedApprovals?: number;
    maxTrackedBots?: number;
  }) {
    const keyBuf =
      typeof options.signingKey === "string"
        ? Buffer.from(options.signingKey, "utf8")
        : Buffer.from(options.signingKey);
    if (keyBuf.length < 32) {
      throw new RangeError("signingKey must be at least 32 bytes");
    }
    this.signingKey = keyBuf;
    this.nowSec = options.nowSec ?? (() => Math.floor(Date.now() / 1000));
    this.maxTrackedApprovals = validatePositiveLimit(
      options.maxTrackedApprovals,
      DEFAULT_MAX_TRACKED_APPROVALS,
      "maxTrackedApprovals",
    );
    this.maxTrackedBots = validatePositiveLimit(
      options.maxTrackedBots,
      DEFAULT_MAX_TRACKED_BOTS,
      "maxTrackedBots",
    );
    this.db = options.db ?? null;
    if (this.db) {
      initActionTicketSchema(this.db);
    }
  }

  getBotPolicyEpoch(botId: string): number {
    if (this.db) {
      return readUnifiedBotEpoch(this.db, botId);
    }
    return this.botEpochs.get(botId) ?? 1;
  }

  private pruneStaleSettledApprovals(): void {
    for (const [id, rec] of this.approvals.entries()) {
      if (rec.status !== "pending" && rec.policyEpoch < this.getBotPolicyEpoch(rec.botId)) {
        this.approvals.delete(id);
      }
    }
  }

  registerApproval(record: Omit<PendingApprovalRecord, "status">): PendingApprovalRecord {
    if (!SHA256_HEX_RE.test(record.payloadSha256)) {
      throw new RangeError("payloadSha256 must be 64 lowercase hex characters");
    }
    if (!Number.isSafeInteger(record.policyEpoch) || record.policyEpoch < 1) {
      throw new RangeError("policyEpoch must be an integer >= 1");
    }
    if (this.db) {
      const db = this.db;
      return runImmediateTx(db, () => {
        const existing = db
          .prepare("SELECT 1 AS present FROM action_ticket_approvals WHERE approval_id = ?")
          .get(record.approvalId) as { present: number } | undefined;
        if (existing) {
          throw new Error(`Approval ${record.approvalId} already exists and cannot be overwritten`);
        }
        const botRow = db
          .prepare("SELECT policy_epoch FROM action_ticket_bot_epochs WHERE bot_id = ?")
          .get(record.botId) as { policy_epoch: number } | undefined;
        if (!botRow) {
          const botCount = db
            .prepare("SELECT COUNT(*) AS cnt FROM action_ticket_bot_epochs")
            .get() as { cnt: number };
          if (botCount.cnt >= this.maxTrackedBots) {
            throw new Error(`Tracked bot epoch capacity (${this.maxTrackedBots}) reached`);
          }
        }
        const currentEpoch = readUnifiedBotEpoch(db, record.botId);
        if (record.policyEpoch < currentEpoch) {
          throw new Error(
            `Approval policyEpoch ${record.policyEpoch} is behind bot current epoch ${currentEpoch}`,
          );
        }
        let approvalCount = (
          db.prepare("SELECT COUNT(*) AS cnt FROM action_ticket_approvals").get() as { cnt: number }
        ).cnt;
        if (approvalCount >= this.maxTrackedApprovals) {
          db.prepare(
            `DELETE FROM action_ticket_approvals
             WHERE status != 'pending'
               AND policy_epoch < COALESCE(
                 (SELECT policy_epoch FROM action_ticket_bot_epochs WHERE bot_id = action_ticket_approvals.bot_id),
                 1
               )`,
          ).run();
          approvalCount = (
            db.prepare("SELECT COUNT(*) AS cnt FROM action_ticket_approvals").get() as {
              cnt: number;
            }
          ).cnt;
          if (approvalCount >= this.maxTrackedApprovals) {
            throw new Error(`Approval store capacity (${this.maxTrackedApprovals}) reached`);
          }
        }
        if (record.policyEpoch > currentEpoch) {
          db.prepare(
            `UPDATE action_ticket_approvals
             SET status = 'void'
             WHERE bot_id = ? AND status = 'pending' AND policy_epoch < ?`,
          ).run(record.botId, record.policyEpoch);
          db.prepare(
            `UPDATE action_tickets
             SET status = 'void'
             WHERE bot_id = ? AND status = 'pending' AND policy_epoch < ?`,
          ).run(record.botId, record.policyEpoch);
          syncUnifiedBotEpoch(db, record.botId, record.policyEpoch);
        } else {
          syncUnifiedBotEpoch(db, record.botId, currentEpoch);
        }
        db.prepare(
          `INSERT INTO action_ticket_approvals
           (approval_id, card_id, bot_id, payload_sha256, policy_epoch, risk_class, status)
           VALUES (?, ?, ?, ?, ?, ?, 'pending')`,
        ).run(
          record.approvalId,
          record.cardId,
          record.botId,
          record.payloadSha256,
          record.policyEpoch,
          record.riskClass,
        );
        return { ...record, status: "pending" };
      });
    }

    if (this.approvals.has(record.approvalId)) {
      throw new Error(`Approval ${record.approvalId} already exists and cannot be overwritten`);
    }
    if (!this.botEpochs.has(record.botId) && this.botEpochs.size >= this.maxTrackedBots) {
      throw new Error(`Tracked bot epoch capacity (${this.maxTrackedBots}) reached`);
    }
    const currentEpoch = this.getBotPolicyEpoch(record.botId);
    if (record.policyEpoch < currentEpoch) {
      throw new Error(
        `Approval policyEpoch ${record.policyEpoch} is behind bot current epoch ${currentEpoch}`,
      );
    }
    if (this.approvals.size >= this.maxTrackedApprovals) {
      this.pruneStaleSettledApprovals();
      if (this.approvals.size >= this.maxTrackedApprovals) {
        throw new Error(`Approval store capacity (${this.maxTrackedApprovals}) reached`);
      }
    }
    if (record.policyEpoch > currentEpoch) {
      for (const rec of this.approvals.values()) {
        if (
          rec.botId === record.botId &&
          rec.status === "pending" &&
          rec.policyEpoch < record.policyEpoch
        ) {
          rec.status = "void";
        }
      }
      this.botEpochs.set(record.botId, record.policyEpoch);
    } else if (!this.botEpochs.has(record.botId)) {
      this.botEpochs.set(record.botId, currentEpoch);
    }
    const stored: PendingApprovalRecord = { ...record, status: "pending" };
    this.approvals.set(record.approvalId, stored);
    return { ...stored };
  }

  getApproval(approvalId: string): PendingApprovalRecord | undefined {
    if (this.db) {
      const row = this.db
        .prepare(
          `SELECT approval_id, card_id, bot_id, payload_sha256, policy_epoch, risk_class, status
           FROM action_ticket_approvals WHERE approval_id = ?`,
        )
        .get(approvalId) as SqliteApprovalRow | undefined;
      if (!row) return undefined;
      return {
        approvalId: row.approval_id,
        cardId: row.card_id,
        botId: row.bot_id,
        payloadSha256: row.payload_sha256,
        policyEpoch: row.policy_epoch,
        riskClass: row.risk_class,
        status: row.status,
      };
    }
    const found = this.approvals.get(approvalId);
    return found ? { ...found } : undefined;
  }

  getIssuedTicket(ticketId: string): ActionTicket | undefined {
    if (this.db) {
      const row = this.db
        .prepare(
          `SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id,
                  policy_epoch, channel, device_binding, exp, nonce, mac, status
           FROM action_tickets WHERE ticket_id = ?`,
        )
        .get(ticketId) as SqliteTicketRow | undefined;
      if (!row) return undefined;
      return {
        ticketId: row.ticket_id,
        cardId: row.card_id,
        approvalId: row.approval_id,
        action: row.action,
        payloadSha256: row.payload_sha256,
        botId: row.bot_id,
        policyEpoch: row.policy_epoch,
        channel: row.channel,
        deviceBinding: row.device_binding,
        exp: row.exp,
        nonce: row.nonce,
        mac: row.mac,
      };
    }
    const found = this.issuedTickets.get(ticketId);
    return found ? { ...found } : undefined;
  }

  bumpPolicyEpoch(botId: string, newEpoch?: number): number {
    if (this.db) {
      const db = this.db;
      return runImmediateTx(db, () => {
        const current = readUnifiedBotEpoch(db, botId);
        const next = Math.max(current + 1, newEpoch ?? current + 1);
        syncUnifiedBotEpoch(db, botId, next);
        const voidedApprovals = db
          .prepare(
            `UPDATE action_ticket_approvals
             SET status = 'void'
             WHERE bot_id = ? AND status = 'pending' AND policy_epoch < ?`,
          )
          .run(botId, next);
        db.prepare(
          `UPDATE action_tickets
           SET status = 'void'
           WHERE bot_id = ? AND status = 'pending' AND policy_epoch < ?`,
        ).run(botId, next);
        return Number(voidedApprovals.changes);
      });
    }
    const current = this.getBotPolicyEpoch(botId);
    const next = Math.max(current + 1, newEpoch ?? current + 1);
    this.botEpochs.set(botId, next);
    let voided = 0;
    for (const rec of this.approvals.values()) {
      if (rec.botId === botId && rec.status === "pending" && rec.policyEpoch < next) {
        rec.status = "void";
        voided += 1;
      }
    }
    return voided;
  }

  voidAllPending(): number {
    if (this.db) {
      const db = this.db;
      return runImmediateTx(db, () => {
        db.prepare("UPDATE action_ticket_bot_epochs SET policy_epoch = policy_epoch + 1").run();
        if (hasTable(db, "bots")) {
          db.prepare("UPDATE bots SET policy_epoch = policy_epoch + 1").run();
        }
        const voidedApprovals = db
          .prepare("UPDATE action_ticket_approvals SET status = 'void' WHERE status = 'pending'")
          .run();
        db.prepare("UPDATE action_tickets SET status = 'void' WHERE status = 'pending'").run();
        return Number(voidedApprovals.changes);
      });
    }
    for (const [botId, epoch] of this.botEpochs.entries()) {
      this.botEpochs.set(botId, epoch + 1);
    }
    let voided = 0;
    for (const rec of this.approvals.values()) {
      if (rec.status === "pending") {
        rec.status = "void";
        voided += 1;
      }
    }
    return voided;
  }

  issueTicket(input: IssueTicketInput): ActionTicket {
    const now = input.nowSec ?? this.nowSec();
    if (this.db) {
      const db = this.db;
      return runImmediateTx(db, () => {
        const approval = this.getApproval(input.approvalId);
        if (!approval) {
          throw new Error(`Cannot issue ticket for unknown approval ${input.approvalId}`);
        }
        if (approval.status !== "pending") {
          throw new Error(
            `Cannot issue ticket for ${approval.status} approval ${input.approvalId}`,
          );
        }
        const currentEpoch = this.getBotPolicyEpoch(approval.botId);
        if (approval.policyEpoch !== currentEpoch) {
          throw new Error(`Approval ${input.approvalId} policyEpoch is stale`);
        }
        let ticketCount = (
          db.prepare("SELECT COUNT(*) AS cnt FROM action_tickets").get() as { cnt: number }
        ).cnt;
        if (ticketCount >= MAX_ISSUED_TICKETS) {
          db.prepare("DELETE FROM action_tickets WHERE exp <= ?").run(now);
          ticketCount = (
            db.prepare("SELECT COUNT(*) AS cnt FROM action_tickets").get() as { cnt: number }
          ).cnt;
          if (ticketCount >= MAX_ISSUED_TICKETS) {
            throw new Error(`Issued ticket capacity (${MAX_ISSUED_TICKETS}) reached`);
          }
        }
        const ttl = ticketTtlSecondsForRisk(approval.riskClass);
        const unsigned: Omit<ActionTicket, "mac"> = {
          ticketId: `tkt_${randomBytes(12).toString("hex")}`,
          cardId: approval.cardId,
          approvalId: approval.approvalId,
          action: input.action,
          payloadSha256: approval.payloadSha256,
          botId: approval.botId,
          policyEpoch: approval.policyEpoch,
          channel: input.channel,
          deviceBinding: input.deviceBinding,
          exp: now + ttl,
          nonce: randomBytes(16).toString("hex"),
        };
        const mac = computeTicketMac(this.signingKey, unsigned);
        const ticket = ActionTicketSchema.parse({ ...unsigned, mac });
        db.prepare(
          `INSERT INTO action_tickets
           (ticket_id, card_id, approval_id, action, payload_sha256, bot_id, policy_epoch,
            channel, device_binding, exp, nonce, mac, status, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', NULL)`,
        ).run(
          ticket.ticketId,
          ticket.cardId,
          ticket.approvalId,
          ticket.action,
          ticket.payloadSha256,
          ticket.botId,
          ticket.policyEpoch,
          ticket.channel,
          ticket.deviceBinding,
          ticket.exp,
          ticket.nonce,
          ticket.mac,
        );
        return { ...ticket };
      });
    }

    const approval = this.approvals.get(input.approvalId);
    if (!approval) {
      throw new Error(`Cannot issue ticket for unknown approval ${input.approvalId}`);
    }
    if (approval.status !== "pending") {
      throw new Error(`Cannot issue ticket for ${approval.status} approval ${input.approvalId}`);
    }
    const currentEpoch = this.getBotPolicyEpoch(approval.botId);
    if (approval.policyEpoch !== currentEpoch) {
      throw new Error(`Approval ${input.approvalId} policyEpoch is stale`);
    }
    const ttl = ticketTtlSecondsForRisk(approval.riskClass);
    const unsigned: Omit<ActionTicket, "mac"> = {
      ticketId: `tkt_${randomBytes(12).toString("hex")}`,
      cardId: approval.cardId,
      approvalId: approval.approvalId,
      action: input.action,
      payloadSha256: approval.payloadSha256,
      botId: approval.botId,
      policyEpoch: approval.policyEpoch,
      channel: input.channel,
      deviceBinding: input.deviceBinding,
      exp: now + ttl,
      nonce: randomBytes(16).toString("hex"),
    };
    const mac = computeTicketMac(this.signingKey, unsigned);
    const ticket = ActionTicketSchema.parse({ ...unsigned, mac });
    this.issuedTickets.set(ticket.ticketId, ticket);
    while (this.issuedTickets.size > MAX_ISSUED_TICKETS) {
      const oldest = this.issuedTickets.keys().next().value;
      if (oldest === undefined) break;
      this.issuedTickets.delete(oldest);
    }
    return { ...ticket };
  }

  consumeTicket(rawTicket: unknown, ctx: ConsumeTicketContext): ConsumeTicketResult {
    const parsed = ActionTicketSchema.safeParse(rawTicket);
    if (!parsed.success) {
      return { ok: false, code: "invalid_ticket", message: "Ticket failed schema validation" };
    }
    const ticket = parsed.data;
    const { mac, ...unsigned } = ticket;
    const expectedMac = computeTicketMac(this.signingKey, unsigned);
    if (!safeTextEqual(mac, expectedMac)) {
      return { ok: false, code: "invalid_mac", message: "Ticket MAC verification failed" };
    }
    const now = ctx.nowSec ?? this.nowSec();
    if (ticket.exp <= now) {
      return { ok: false, code: "ticket_expired", message: "Ticket has expired" };
    }
    if (ctx.channel !== ticket.channel) {
      return {
        ok: false,
        code: "channel_mismatch",
        message: "Ticket channel does not match authenticated transport channel",
      };
    }
    if (!safeTextEqual(ticket.deviceBinding, ctx.deviceBinding)) {
      return {
        ok: false,
        code: "device_binding_mismatch",
        message: "Ticket deviceBinding does not match authenticated caller",
      };
    }

    if (this.db) {
      const db = this.db;
      return runImmediateTx(db, () => {
        const approval = this.getApproval(ticket.approvalId);
        if (!approval) {
          return { ok: false, code: "approval_not_found", message: "Approval record not found" };
        }
        const auth = authorizeChannelAction({
          channel: ctx.channel,
          paired: ctx.paired,
          biometricVerified: ctx.biometricVerified,
          action: ticket.action,
          riskClass: approval.riskClass,
        });
        if (!auth.allowed) {
          return {
            ok: false,
            code: auth.code === "allowed" ? "channel_tier_denied" : auth.code,
            trustLevel: auth.trustLevel,
            message: auth.message,
          };
        }
        if (approval.cardId !== ticket.cardId) {
          return { ok: false, code: "card_mismatch", message: "Ticket cardId mismatch" };
        }
        if (approval.botId !== ticket.botId) {
          return { ok: false, code: "bot_mismatch", message: "Ticket botId mismatch" };
        }
        if (!safeTextEqual(approval.payloadSha256, ticket.payloadSha256)) {
          return {
            ok: false,
            code: "payload_sha256_mismatch",
            message: "Ticket payloadSha256 does not match approval",
          };
        }
        if (
          approval.policyEpoch !== ticket.policyEpoch ||
          ticket.policyEpoch !== this.getBotPolicyEpoch(ticket.botId)
        ) {
          return {
            ok: false,
            code: "policy_epoch_mismatch",
            message: "Ticket policyEpoch is stale",
          };
        }
        const existingByTicketId = db
          .prepare("SELECT status, nonce FROM action_tickets WHERE ticket_id = ?")
          .get(ticket.ticketId) as { status: string; nonce: string } | undefined;
        const existingByNonce = db
          .prepare("SELECT ticket_id, status FROM action_tickets WHERE nonce = ?")
          .get(ticket.nonce) as { ticket_id: string; status: string } | undefined;
        if (
          existingByTicketId?.status === "consumed" ||
          existingByNonce?.status === "consumed" ||
          (existingByNonce && existingByNonce.ticket_id !== ticket.ticketId)
        ) {
          return { ok: false, code: "ticket_already_used", message: "Ticket already consumed" };
        }
        if (existingByTicketId?.status === "void" || existingByNonce?.status === "void") {
          return {
            ok: false,
            code: "approval_not_pending",
            message: "Ticket has been voided",
          };
        }
        if (approval.status !== "pending") {
          return {
            ok: false,
            code: "approval_not_pending",
            message: `Approval is ${approval.status} and cannot be consumed`,
          };
        }
        const cas = db
          .prepare(
            `UPDATE action_ticket_approvals
             SET status = 'consumed'
             WHERE approval_id = ? AND status = 'pending' AND policy_epoch = ?`,
          )
          .run(ticket.approvalId, ticket.policyEpoch);
        if (Number(cas.changes) !== 1) {
          return {
            ok: false,
            code: "approval_not_pending",
            message: "Approval could not be consumed atomically",
          };
        }
        if (existingByTicketId) {
          db.prepare(
            "UPDATE action_tickets SET status = 'consumed', consumed_at = ? WHERE ticket_id = ?",
          ).run(now, ticket.ticketId);
        } else {
          db.prepare(
            `INSERT INTO action_tickets
             (ticket_id, card_id, approval_id, action, payload_sha256, bot_id, policy_epoch,
              channel, device_binding, exp, nonce, mac, status, consumed_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'consumed', ?)`,
          ).run(
            ticket.ticketId,
            ticket.cardId,
            ticket.approvalId,
            ticket.action,
            ticket.payloadSha256,
            ticket.botId,
            ticket.policyEpoch,
            ticket.channel,
            ticket.deviceBinding,
            ticket.exp,
            ticket.nonce,
            ticket.mac,
            now,
          );
        }
        return {
          ok: true,
          code: "consumed",
          trustLevel: "owner",
          approvalId: ticket.approvalId,
          cardId: ticket.cardId,
          botId: ticket.botId,
          action: ticket.action,
          message: "Action ticket consumed",
        };
      });
    }

    const approval = this.approvals.get(ticket.approvalId);
    if (!approval) {
      return { ok: false, code: "approval_not_found", message: "Approval record not found" };
    }
    const auth = authorizeChannelAction({
      channel: ctx.channel,
      paired: ctx.paired,
      biometricVerified: ctx.biometricVerified,
      action: ticket.action,
      riskClass: approval.riskClass,
    });
    if (!auth.allowed) {
      return {
        ok: false,
        code: auth.code === "allowed" ? "channel_tier_denied" : auth.code,
        trustLevel: auth.trustLevel,
        message: auth.message,
      };
    }
    if (approval.cardId !== ticket.cardId) {
      return { ok: false, code: "card_mismatch", message: "Ticket cardId mismatch" };
    }
    if (approval.botId !== ticket.botId) {
      return { ok: false, code: "bot_mismatch", message: "Ticket botId mismatch" };
    }
    if (!safeTextEqual(approval.payloadSha256, ticket.payloadSha256)) {
      return {
        ok: false,
        code: "payload_sha256_mismatch",
        message: "Ticket payloadSha256 does not match approval",
      };
    }
    if (
      approval.policyEpoch !== ticket.policyEpoch ||
      ticket.policyEpoch !== this.getBotPolicyEpoch(ticket.botId)
    ) {
      return {
        ok: false,
        code: "policy_epoch_mismatch",
        message: "Ticket policyEpoch is stale",
      };
    }
    if (this.consumedTickets.has(ticket.ticketId) || this.consumedNonces.has(ticket.nonce)) {
      return { ok: false, code: "ticket_already_used", message: "Ticket already consumed" };
    }
    if (approval.status !== "pending") {
      return {
        ok: false,
        code: "approval_not_pending",
        message: `Approval is ${approval.status} and cannot be consumed`,
      };
    }
    approval.status = "consumed";
    addBoundedSet(this.consumedTickets, ticket.ticketId, MAX_CONSUMED_RECORDS);
    addBoundedSet(this.consumedNonces, ticket.nonce, MAX_CONSUMED_RECORDS);
    return {
      ok: true,
      code: "consumed",
      trustLevel: "owner",
      approvalId: ticket.approvalId,
      cardId: ticket.cardId,
      botId: ticket.botId,
      action: ticket.action,
      message: "Action ticket consumed",
    };
  }
}

export const PushNotificationKindSchema = z.enum([
  "approval",
  "question",
  "takeover",
  "signoff",
  "delegation",
  "governance",
  "estop",
]);

export type PushNotificationKind = z.infer<typeof PushNotificationKindSchema>;

export const PushPayloadSchema = z
  .object({
    botName: z.string().trim().min(1).max(64),
    kind: PushNotificationKindSchema,
    count: z.number().int().positive().max(999).optional(),
    cardId: z.string().regex(/^[a-zA-Z0-9._-]{1,64}$/),
  })
  .strict();

export type PushPayload = Readonly<z.infer<typeof PushPayloadSchema>>;

const PUSH_KIND_LABELS: Record<PushNotificationKind, string> = {
  approval: "작업",
  question: "질문",
  takeover: "직접 제어",
  signoff: "산출물 검수",
  delegation: "코딩 위임",
  governance: "비용 점검",
  estop: "긴급 정지",
};

export const SHARED_SECRET_PATTERNS: ReadonlyArray<{ kind: string; pattern: RegExp }> = [
  { kind: "github_token", pattern: /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b/ },
  { kind: "github_pat", pattern: /\bgithub_pat_[A-Za-z0-9_]{20,}\b/ },
  { kind: "gitlab_pat", pattern: /\bglpat-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "api_sk_token", pattern: /\bsk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{16,}\b/ },
  { kind: "stripe_key", pattern: /\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b/ },
  { kind: "webhook_secret", pattern: /\bwhsec_[A-Za-z0-9]{16,}\b/ },
  { kind: "xai_token", pattern: /\bxai-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "aws_access_key", pattern: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/ },
  { kind: "google_api_key", pattern: /\bAIza[0-9A-Za-z_-]{35}\b/ },
  { kind: "google_oauth_token", pattern: /\bya29\.[A-Za-z0-9._-]{20,}\b/ },
  { kind: "telegram_bot_token", pattern: /\b\d{8,10}:AA[A-Za-z0-9_-]{30,}\b/ },
  {
    kind: "discord_bot_token",
    pattern: /\b[MN][A-Za-z\d]{23,28}\.[A-Za-z\d_-]{6}\.[A-Za-z\d_-]{27,}\b/,
  },
  { kind: "hf_token", pattern: /\bhf_[A-Za-z0-9]{20,}\b/ },
  { kind: "npm_token", pattern: /\bnpm_[A-Za-z0-9]{20,}\b/ },
  { kind: "af_broker_token", pattern: /\baf_(?:tok|cap)_[A-Za-z0-9_-]{8,}\b/ },
  { kind: "vault_ref", pattern: /\bvault:[A-Za-z0-9._:/-]+\b/i },
  { kind: "pem_private_key", pattern: /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/ },
  {
    kind: "jwt_token",
    pattern: /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/,
  },
  {
    kind: "bearer_token",
    pattern:
      /(?:(?:Authorization|Proxy-Authorization)\s*:\s*Bearer\s+[A-Za-z0-9._~+/=-]{8,}|\bBearer\s+(?=[A-Za-z0-9._~+/=-]*[0-9._+/=-])[A-Za-z0-9._~+/=-]{12,})\b/i,
  },
  {
    kind: "basic_auth",
    pattern:
      /(?:(?:Authorization|Proxy-Authorization)\s*:\s*Basic\s+[A-Za-z0-9+/]{8,}={0,2}|\bBasic\s+(?=[A-Za-z0-9+/]*[0-9+/=])[A-Za-z0-9+/]{16,}={0,2})\b/,
  },
  { kind: "slack_token", pattern: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/ },
  { kind: "uri_credentials", pattern: /\b[a-z][a-z0-9+.-]*:\x2f\x2f[^/\s:@]*:[^/\s@]+@/i },
];

const PUSH_EXTRA_LEAK_PATTERNS: ReadonlyArray<{ kind: string; pattern: RegExp }> = [
  { kind: "url_leak", pattern: /\bhttps?:\x2f\x2f\S+/i },
  { kind: "email_leak", pattern: /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/ },
];

export function detectSecretToken(
  text: string,
  extraForbiddenValues: readonly string[] = [],
): string | null {
  for (const { kind, pattern } of SHARED_SECRET_PATTERNS) {
    if (pattern.test(text)) return kind;
  }
  const lower = text.toLowerCase();
  for (const secret of extraForbiddenValues) {
    if (secret.length < 6) continue;
    if (text.includes(secret) || lower.includes(secret.toLowerCase())) {
      return "forbidden_secret_plaintext";
    }
    const b64 = Buffer.from(secret, "utf8").toString("base64");
    if (b64.length >= 8 && text.includes(b64)) {
      return "forbidden_secret_base64";
    }
    const urlEncoded = encodeURIComponent(secret);
    if (urlEncoded !== secret && text.includes(urlEncoded)) {
      return "forbidden_secret_urlencoded";
    }
  }
  return null;
}

export function detectOutboundSecretLeak(
  text: string,
  extraForbiddenValues: readonly string[] = [],
): string | null {
  const secretHit = detectSecretToken(text, extraForbiddenValues);
  if (secretHit) return secretHit;
  for (const { kind, pattern } of PUSH_EXTRA_LEAK_PATTERNS) {
    if (pattern.test(text)) return kind;
  }
  return null;
}

export interface SafePushMessage {
  title: string;
  body: string;
  cardId: string;
  kind: PushNotificationKind;
}

export function buildSecretFreePushNotification(
  payload: PushPayload,
  extraForbiddenValues: readonly string[] = [],
): SafePushMessage {
  const parsed = PushPayloadSchema.safeParse(payload);
  if (!parsed.success) {
    throw new Error(`Invalid push payload: ${z.prettifyError(parsed.error)}`);
  }
  const { botName, kind, count, cardId } = parsed.data;
  const label = PUSH_KIND_LABELS[kind];
  const suffix = count !== undefined && count > 1 ? ` (${count}건)` : "";
  const body = `${botName}: ${label} 승인 필요${suffix}`;
  const title = "AgentFlow Desk";
  const leak =
    detectOutboundSecretLeak(botName, extraForbiddenValues) ??
    detectOutboundSecretLeak(body, extraForbiddenValues);
  if (leak) {
    throw new Error(`Outbound push blocked by leak detector (${leak})`);
  }
  return { title, body, cardId, kind };
}
