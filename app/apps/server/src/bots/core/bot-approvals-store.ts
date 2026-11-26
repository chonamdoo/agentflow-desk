import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type ActionClass,
  ActionClassSchema,
  type ApprovalChannel,
  ApprovalChannelSchema,
  type BotApproval,
  BotApprovalSchema,
  Sha256HexSchema,
} from "@codeden/contracts/bots";
import { z } from "zod";
import { type ApprovalSummaryInput, writeApprovalSummary } from "./bot-approval-summary";
import {
  assertApprovalChannelAuthorized,
  BotStoreError,
  getMaxApprovalTtlSec,
  isEphemeralBotExpired,
  isEstopFlagActive,
  runInImmediateTx,
} from "./bot-validation";
import { readActiveVitestFaults } from "./vitest-fault-harness";

export const ExtendedApprovalActionClassSchema = z.union([
  ActionClassSchema,
  z.enum(["deliverable_signoff", "resume_run"]),
]);
export type ApprovalActionClass = z.infer<typeof ExtendedApprovalActionClassSchema>;

const ExtendedBotApprovalSchema = z.object({
  ...BotApprovalSchema.shape,
  actionClass: ExtendedApprovalActionClassSchema,
});

export interface CreateApprovalInput {
  readonly approvalId?: string;
  readonly botId: string;
  readonly runId: string;
  readonly actionId: string;
  readonly actionClass: ApprovalActionClass;
  readonly reversible?: boolean;
  readonly tainted?: boolean;
  readonly payloadSha256: string;
  readonly ttlSec: number;
  /** Server-verified tool/target/amount shown on the owner's approval card (omit if unknown). */
  readonly summary?: ApprovalSummaryInput;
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

type SqlRow = Record<string, unknown>;

export function mapApprovalRow(row: SqlRow): BotApproval {
  const parsed = ExtendedBotApprovalSchema.parse({
    approvalId: String(row.approval_id),
    botId: String(row.bot_id),
    runId: String(row.run_id),
    actionId: String(row.action_id),
    actionClass: String(row.action_class),
    reversible: Number(row.reversible) === 1,
    tainted: Number(row.tainted) === 1,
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
  return parsed as unknown as BotApproval;
}

function toBaseActionClassForChannelCheck(actionClass: ApprovalActionClass): ActionClass {
  if (actionClass === "deliverable_signoff" || actionClass === "resume_run") {
    return "bot_contact";
  }
  return actionClass;
}

export function createApprovalRequestRecord(
  db: DatabaseSync,
  input: CreateApprovalInput,
  nowMs: number,
): BotApproval {
  const actionClass = ExtendedApprovalActionClassSchema.parse(input.actionClass);
  const payloadSha256 = Sha256HexSchema.parse(input.payloadSha256);
  const reversible = input.reversible === true ? 1 : 0;
  const tainted = input.tainted === false ? 0 : 1;
  const maxTtl = getMaxApprovalTtlSec(toBaseActionClassForChannelCheck(actionClass));
  if (!Number.isInteger(input.ttlSec) || input.ttlSec <= 0) {
    throw new BotStoreError("invalid_ttl", "Approval ttlSec must be a positive integer");
  }
  if (input.ttlSec > maxTtl) {
    throw new BotStoreError(
      "ttl_exceeds_class_limit",
      `Approval ttlSec (${input.ttlSec}) exceeds max (${maxTtl}s) for '${actionClass}'`,
    );
  }
  const approvalId = input.approvalId ?? `apr_${randomUUID().replaceAll("-", "")}`;
  return runInImmediateTx(db, () => {
    if (isEstopFlagActive(db)) {
      throw new BotStoreError("estop_active", "Cannot create approval while estop is active");
    }
    const bot = db
      .prepare("SELECT bot_id, kind, policy_epoch, state, expires_at FROM bots WHERE bot_id = ?")
      .get(input.botId) as
      | {
          bot_id: string;
          kind: string;
          policy_epoch: number;
          state: string;
          expires_at: number | null;
        }
      | undefined;
    if (!bot) throw new BotStoreError("bot_not_found", `Bot '${input.botId}' not found`);
    if (
      bot.state !== "active" ||
      isEphemeralBotExpired({ kind: bot.kind, expiresAt: bot.expires_at }, nowMs)
    ) {
      throw new BotStoreError("bot_not_active", `Bot '${input.botId}' is not active`);
    }
    const expiresAt = nowMs + input.ttlSec * 1000;
    db.prepare(
      `INSERT INTO bot_approvals (
         approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256,
         policy_epoch, status, created_at, expires_at, approved_at, consumed_at, approved_by, channel
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?, NULL, NULL, NULL, NULL)`,
    ).run(
      approvalId,
      bot.bot_id,
      input.runId,
      input.actionId,
      actionClass,
      reversible,
      tainted,
      payloadSha256,
      bot.policy_epoch,
      nowMs,
      expiresAt,
    );
    if (input.summary !== undefined) writeApprovalSummary(db, approvalId, input.summary);
    const row = db
      .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
      .get(approvalId) as SqlRow;
    return mapApprovalRow(row);
  });
}

export function approveRequestRecord(
  db: DatabaseSync,
  approvalId: string,
  opts: {
    readonly approvedBy: string;
    readonly channel: ApprovalChannel;
    readonly paired?: boolean;
    readonly biometricVerified?: boolean;
    readonly nowMs: number;
  },
): BotApproval | null {
  const channel = ApprovalChannelSchema.parse(opts.channel);
  return runInImmediateTx(db, () => {
    if (isEstopFlagActive(db)) return null;
    const existing = db
      .prepare(
        "SELECT bot_id, policy_epoch, action_class, reversible, tainted FROM bot_approvals WHERE approval_id = ?",
      )
      .get(approvalId) as
      | {
          bot_id: string;
          policy_epoch: number;
          action_class: ApprovalActionClass;
          reversible: number;
          tainted: number;
        }
      | undefined;
    if (!existing) return null;
    assertApprovalChannelAuthorized(
      toBaseActionClassForChannelCheck(existing.action_class),
      channel,
      {
        paired: opts.paired,
        biometricVerified: opts.biometricVerified,
        reversible: existing.reversible === 1,
        tainted: existing.tainted === 1,
      },
    );
    const bot = db
      .prepare("SELECT kind, policy_epoch, state, expires_at FROM bots WHERE bot_id = ?")
      .get(existing.bot_id) as
      | { kind: string; policy_epoch: number; state: string; expires_at: number | null }
      | undefined;
    if (
      bot?.state !== "active" ||
      bot.policy_epoch !== existing.policy_epoch ||
      isEphemeralBotExpired({ kind: bot.kind, expiresAt: bot.expires_at }, opts.nowMs)
    ) {
      return null;
    }
    const upd = db
      .prepare(
        `UPDATE bot_approvals
            SET status = 'approved', approved_at = ?, approved_by = ?, channel = ?
          WHERE approval_id = ? AND status = 'pending' AND policy_epoch = ? AND expires_at > ?`,
      )
      .run(opts.nowMs, opts.approvedBy, channel, approvalId, bot.policy_epoch, opts.nowMs);
    if (Number(upd.changes) !== 1) return null;
    const row = db
      .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
      .get(approvalId) as SqlRow;
    return mapApprovalRow(row);
  });
}

export function consumeApprovalRecord(
  db: DatabaseSync,
  input: {
    readonly approvalId: string;
    readonly botId: string;
    readonly runId: string;
    readonly actionId?: string;
    readonly actionClass: ApprovalActionClass | string;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly nowMs: number;
  },
): ConsumeApprovalResult {
  const faults = readActiveVitestFaults();
  const payloadSha256 = Sha256HexSchema.parse(input.payloadSha256);
  const runId = input.runId.trim();
  const actionClass = input.actionClass.trim();
  const actionId = input.actionId?.trim();
  if (!runId || !actionClass) {
    return { consumed: false, reason: "not_consumable" };
  }
  return runInImmediateTx(db, () => {
    if (!faults?.disableApprovalEstopCheck && isEstopFlagActive(db)) {
      return { consumed: false, reason: "estop_active" };
    }
    const bot = db
      .prepare("SELECT kind, policy_epoch, state, expires_at FROM bots WHERE bot_id = ?")
      .get(input.botId) as
      | { kind: string; policy_epoch: number; state: string; expires_at: number | null }
      | undefined;
    if (!bot) return { consumed: false, reason: "bot_not_found" };
    if (
      bot.state !== "active" ||
      isEphemeralBotExpired({ kind: bot.kind, expiresAt: bot.expires_at }, input.nowMs)
    ) {
      return { consumed: false, reason: "bot_not_active" };
    }
    if (!faults?.disableApprovalCasEpochCheck && bot.policy_epoch !== input.policyEpoch) {
      return { consumed: false, reason: "epoch_mismatch" };
    }

    const actionIdClause = actionId ? "AND (action_id = '' OR action_id = ?)" : "";
    if (faults?.disableApprovalSingleUseCheck) {
      const faultParams = actionId
        ? [input.approvalId, input.botId, runId, actionClass, payloadSha256, actionId, input.nowMs]
        : [input.approvalId, input.botId, runId, actionClass, payloadSha256, input.nowMs];
      const row = db
        .prepare(
          `SELECT * FROM bot_approvals
            WHERE approval_id = ? AND bot_id = ? AND run_id = ? AND action_class = ? AND payload_sha256 = ? ${actionIdClause} AND expires_at > ?
              AND status IN ('approved', 'consumed')`,
        )
        .get(...faultParams) as SqlRow | undefined;
      if (!row) return { consumed: false, reason: "not_consumable" };
      db.prepare(
        "UPDATE bot_approvals SET status = 'consumed', consumed_at = ? WHERE approval_id = ?",
      ).run(input.nowMs, input.approvalId);
      const updated = db
        .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
        .get(input.approvalId) as SqlRow;
      return { consumed: true, approval: mapApprovalRow(updated) };
    }

    const epochClause = faults?.disableApprovalCasEpochCheck ? "" : "AND policy_epoch = ?";
    const sql = `UPDATE bot_approvals
        SET status = 'consumed', consumed_at = ?
      WHERE approval_id = ?
        AND bot_id = ?
        AND run_id = ?
        AND action_class = ?
        AND status = 'approved'
        AND consumed_at IS NULL
        AND payload_sha256 = ?
        ${actionIdClause}
        ${epochClause}
        AND expires_at > ?`;
    const params: Array<string | number> = [
      input.nowMs,
      input.approvalId,
      input.botId,
      runId,
      actionClass,
      payloadSha256,
    ];
    if (actionId) params.push(actionId);
    if (!faults?.disableApprovalCasEpochCheck) params.push(input.policyEpoch);
    params.push(input.nowMs);
    const upd = db.prepare(sql).run(...params);
    if (Number(upd.changes) !== 1) {
      return { consumed: false, reason: "not_consumable" };
    }
    const row = db
      .prepare("SELECT * FROM bot_approvals WHERE approval_id = ?")
      .get(input.approvalId) as SqlRow;
    return { consumed: true, approval: mapApprovalRow(row) };
  });
}

export function expireStaleApprovalsRecord(db: DatabaseSync, nowMs: number): number {
  return runInImmediateTx(db, () => {
    const res = db
      .prepare(
        `UPDATE bot_approvals
            SET status = 'expired'
          WHERE status IN ('pending', 'approved') AND expires_at <= ?`,
      )
      .run(nowMs);
    return Number(res.changes);
  });
}
