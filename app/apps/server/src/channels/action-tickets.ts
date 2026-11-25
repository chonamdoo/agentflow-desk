import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { runInImmediateTx } from "../bots/core/bot-validation";
import { bootstrapBotSchemaIfMissing } from "../bots/core/ddl-bootstrap";
import { readActiveVitestFaults } from "../bots/core/vitest-fault-harness";
import { initActionTicketSchema } from "../bots/omnichannel/omnichannel-tickets";
import {
  ChannelGatewayError,
  type ChannelProvider,
  ChannelProviderSchema,
  isExpiredTimestamp,
  resolveBoundedTtlMs,
} from "./pairing-store";

export type ChannelActionOp = "approve" | "decide";

export interface ChannelActionTicket {
  readonly actionId: string;
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly project: string;
  readonly run: string;
  readonly actionKey: string;
  readonly op: ChannelActionOp;
  readonly choiceIndex?: number;
  readonly choiceKey?: string;
  readonly createdAt: string;
  readonly expiresAt: string;
  readonly consumedAt: string | null;
}

export interface IssueChannelActionTicketInput {
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly project: string;
  readonly run: string;
  readonly actionKey: string;
  readonly op: string;
  readonly choiceIndex?: number;
  readonly choiceKey?: string;
  readonly ttlMs?: number;
}

export interface ActionTicketConsumerIdentity {
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly allowedProjects?: readonly string[];
}

export interface ChannelBoardCardView {
  readonly projectId: string;
  readonly cardKey: string;
  readonly runId: string | null;
  readonly cardState: string;
  readonly runDone: boolean;
}

export interface ChannelBoardStatus {
  readonly cards: readonly ChannelBoardCardView[];
}

export interface ChannelActionTicketStoreOptions {
  readonly now?: () => number;
  readonly db?: DatabaseSync;
  readonly signingKey?: Buffer | string;
  readonly skipSchemaInit?: boolean;
}

const ALLOWED_CHANNEL_ACTION_OPS: ReadonlySet<string> = new Set(["approve", "decide"]);
const DEFAULT_TICKET_TTL_MS = 10 * 60_000;
const MAX_TICKET_TTL_MS = 60 * 60_000;
const MAX_ACTIVE_ACTION_TICKETS = 256;
export const CHANNEL_ACTION_TICKET_BOT_ID = "__channel_gateway__";

const COMPLETED_BOARD_CARD_STATES: ReadonlySet<string> = new Set([
  "DONE",
  "READY_TO_MERGE",
  "PR_OPEN",
  "MERGED",
]);

interface SerializedChannelTicketPayload {
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly project: string;
  readonly run: string;
  readonly actionKey: string;
  readonly op: ChannelActionOp;
  readonly choiceIndex?: number;
  readonly choiceKey?: string;
  readonly createdAt: string;
  readonly expiresAt: string;
}

interface SqliteChannelActionTicketRow {
  readonly ticket_id: string;
  readonly card_id: string;
  readonly approval_id: string;
  readonly action: string;
  readonly payload_sha256: string;
  readonly bot_id: string;
  readonly policy_epoch: number;
  readonly channel: string;
  readonly device_binding: string;
  readonly exp: number;
  readonly nonce: string;
  readonly mac: string;
  readonly status: "pending" | "consumed" | "void";
  readonly consumed_at: number | null;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function safeTextEqual(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  if (bufA.length !== bufB.length) return false;
  return timingSafeEqual(bufA, bufB);
}

function computeChannelTicketMac(
  signingKey: Buffer,
  fields: {
    readonly ticketId: string;
    readonly cardId: string;
    readonly payloadSha256: string;
    readonly action: ChannelActionOp;
    readonly channel: ChannelProvider;
    readonly deviceBinding: string;
    readonly exp: number;
    readonly nonce: string;
  },
): string {
  const canonical = JSON.stringify([
    fields.ticketId,
    fields.cardId,
    fields.payloadSha256,
    CHANNEL_ACTION_TICKET_BOT_ID,
    1,
    fields.action,
    fields.channel,
    fields.deviceBinding,
    fields.exp,
    fields.nonce,
  ]);
  return createHmac("sha256", signingKey).update(canonical, "utf8").digest("hex");
}

function normalizeSigningKey(key: Buffer | string | undefined): {
  readonly key: Buffer;
  readonly explicit: boolean;
} {
  if (key === undefined) {
    return { key: randomBytes(32), explicit: false };
  }
  const buf = typeof key === "string" ? Buffer.from(key, "utf8") : Buffer.from(key);
  if (buf.length < 32) {
    throw new RangeError("ChannelActionTicketStore signingKey must be at least 32 bytes");
  }
  return { key: buf, explicit: true };
}

function parseSerializedPayload(raw: string): SerializedChannelTicketPayload | null {
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (
      typeof parsed.recordId !== "string" ||
      typeof parsed.provider !== "string" ||
      typeof parsed.channelId !== "string" ||
      typeof parsed.project !== "string" ||
      typeof parsed.run !== "string" ||
      typeof parsed.actionKey !== "string" ||
      (parsed.op !== "approve" && parsed.op !== "decide") ||
      typeof parsed.createdAt !== "string" ||
      typeof parsed.expiresAt !== "string"
    ) {
      return null;
    }
    const provider = ChannelProviderSchema.safeParse(parsed.provider);
    if (!provider.success) return null;
    if (
      parsed.choiceIndex !== undefined &&
      (typeof parsed.choiceIndex !== "number" ||
        !Number.isInteger(parsed.choiceIndex) ||
        parsed.choiceIndex < 0)
    ) {
      return null;
    }
    if (parsed.choiceKey !== undefined && typeof parsed.choiceKey !== "string") {
      return null;
    }
    return {
      recordId: parsed.recordId,
      provider: provider.data,
      channelId: parsed.channelId,
      project: parsed.project,
      run: parsed.run,
      actionKey: parsed.actionKey,
      op: parsed.op,
      ...(parsed.choiceIndex !== undefined ? { choiceIndex: parsed.choiceIndex } : {}),
      ...(parsed.choiceKey !== undefined ? { choiceKey: parsed.choiceKey } : {}),
      createdAt: parsed.createdAt,
      expiresAt: parsed.expiresAt,
    };
  } catch {
    return null;
  }
}

function rowToChannelTicket(row: SqliteChannelActionTicketRow): ChannelActionTicket | null {
  const expectedSha = sha256Hex(row.approval_id);
  if (!safeTextEqual(row.payload_sha256, expectedSha)) {
    return null;
  }
  const payload = parseSerializedPayload(row.approval_id);
  if (!payload) return null;
  const consumedAt =
    row.status === "consumed" && row.consumed_at !== null
      ? new Date(row.consumed_at).toISOString()
      : null;
  return Object.freeze({
    actionId: row.ticket_id,
    recordId: payload.recordId,
    provider: payload.provider,
    channelId: payload.channelId,
    project: payload.project,
    run: payload.run,
    actionKey: payload.actionKey,
    op: payload.op,
    ...(payload.choiceIndex !== undefined ? { choiceIndex: payload.choiceIndex } : {}),
    ...(payload.choiceKey !== undefined ? { choiceKey: payload.choiceKey } : {}),
    createdAt: payload.createdAt,
    expiresAt: payload.expiresAt,
    consumedAt,
  });
}

export function isRunCompletedFromBoard(card: ChannelBoardCardView): boolean {
  return card.runDone === true && COMPLETED_BOARD_CARD_STATES.has(card.cardState);
}

export class ChannelActionTicketStore {
  private readonly now: () => number;
  private readonly db: DatabaseSync | null;
  private readonly signingKey: Buffer;
  private readonly explicitSigningKey: boolean;
  private readonly tickets = new Map<string, ChannelActionTicket>();

  constructor(nowOrOptions: (() => number) | ChannelActionTicketStoreOptions = Date.now) {
    if (typeof nowOrOptions === "function") {
      this.now = nowOrOptions;
      this.db = null;
      const normalized = normalizeSigningKey(undefined);
      this.signingKey = normalized.key;
      this.explicitSigningKey = normalized.explicit;
      return;
    }
    this.now = nowOrOptions.now ?? Date.now;
    this.db = nowOrOptions.db ?? null;
    const normalized = normalizeSigningKey(nowOrOptions.signingKey);
    this.signingKey = normalized.key;
    this.explicitSigningKey = normalized.explicit;
    if (this.db) {
      bootstrapBotSchemaIfMissing(
        this.db,
        ["action_tickets"],
        (database) => initActionTicketSchema(database),
        { skipSchemaInit: nowOrOptions.skipSchemaInit },
      );
    }
  }

  issue(input: IssueChannelActionTicketInput): ChannelActionTicket {
    if (!ALLOWED_CHANNEL_ACTION_OPS.has(input.op)) {
      throw new ChannelGatewayError(
        403,
        "channel_action_op_forbidden",
        `Action op ${input.op} cannot be delegated to channel gateway`,
      );
    }
    const provider = ChannelProviderSchema.parse(input.provider);
    if (
      !input.recordId.trim() ||
      !input.channelId.trim() ||
      !input.project.trim() ||
      !input.run.trim() ||
      !input.actionKey.trim()
    ) {
      throw new ChannelGatewayError(
        400,
        "invalid_action_ticket",
        "Action ticket requires recordId, channelId, project, run, and actionKey",
      );
    }
    if (
      input.choiceIndex !== undefined &&
      (typeof input.choiceIndex !== "number" ||
        !Number.isInteger(input.choiceIndex) ||
        input.choiceIndex < 0)
    ) {
      throw new ChannelGatewayError(
        400,
        "invalid_decide_ticket",
        "Decision action ticket choiceIndex must be a non-negative integer",
      );
    }
    if (
      input.op === "decide" &&
      input.choiceIndex === undefined &&
      !(input.choiceKey && input.choiceKey.trim().length > 0)
    ) {
      throw new ChannelGatewayError(
        400,
        "invalid_decide_ticket",
        "Decision action ticket requires explicit choiceIndex or choiceKey",
      );
    }
    const ttlMs = resolveBoundedTtlMs(input.ttlMs, DEFAULT_TICKET_TTL_MS, 5_000, MAX_TICKET_TTL_MS);
    const nowMs = this.now();
    const recordId = input.recordId.trim();
    const channelId = input.channelId.trim();
    const project = input.project.trim();
    const run = input.run.trim();
    const actionKey = input.actionKey.trim();
    const op = input.op as ChannelActionOp;
    const createdAt = new Date(nowMs).toISOString();
    const expiresAtMs = nowMs + ttlMs;
    const expiresAt = new Date(expiresAtMs).toISOString();
    const actionId = `act_${randomBytes(18).toString("base64url")}`;
    const ticket: ChannelActionTicket = Object.freeze({
      actionId,
      recordId,
      provider,
      channelId,
      project,
      run,
      actionKey,
      op,
      ...(input.choiceIndex !== undefined ? { choiceIndex: input.choiceIndex } : {}),
      ...(input.choiceKey !== undefined ? { choiceKey: input.choiceKey } : {}),
      createdAt,
      expiresAt,
      consumedAt: null,
    });

    if (this.db) {
      const db = this.db;
      return runInImmediateTx(db, () => {
        this.pruneSqliteExpiredAndSettled(db, nowMs);
        const activeCount = (
          db
            .prepare(
              "SELECT COUNT(*) AS cnt FROM action_tickets WHERE bot_id = ? AND status != 'void'",
            )
            .get(CHANNEL_ACTION_TICKET_BOT_ID) as { cnt: number }
        ).cnt;
        if (activeCount >= MAX_ACTIVE_ACTION_TICKETS) {
          throw new ChannelGatewayError(
            429,
            "action_ticket_queue_full",
            "Too many active channel action tickets",
          );
        }
        const serializedPayload = JSON.stringify({
          recordId,
          provider,
          channelId,
          project,
          run,
          actionKey,
          op,
          ...(input.choiceIndex !== undefined ? { choiceIndex: input.choiceIndex } : {}),
          ...(input.choiceKey !== undefined ? { choiceKey: input.choiceKey } : {}),
          createdAt,
          expiresAt,
        });
        const payloadSha256 = sha256Hex(serializedPayload);
        const cardId = `channel:${project}:${run}`;
        const deviceBinding = `${recordId}:${channelId}`;
        const expSec = Math.max(1, Math.ceil(expiresAtMs / 1000));
        const nonce = randomBytes(16).toString("hex");
        const mac = computeChannelTicketMac(this.signingKey, {
          ticketId: actionId,
          cardId,
          payloadSha256,
          action: op,
          channel: provider,
          deviceBinding,
          exp: expSec,
          nonce,
        });
        db.prepare(
          `INSERT INTO action_tickets (
            ticket_id, card_id, approval_id, action, payload_sha256, bot_id, policy_epoch,
            channel, device_binding, exp, nonce, mac, status, consumed_at
          ) VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, ?, ?, ?, 'pending', NULL)`,
        ).run(
          actionId,
          cardId,
          serializedPayload,
          op,
          payloadSha256,
          CHANNEL_ACTION_TICKET_BOT_ID,
          provider,
          deviceBinding,
          expSec,
          nonce,
          mac,
        );
        return ticket;
      });
    }

    this.pruneExpiredAndConsumed(nowMs);
    if (this.tickets.size >= MAX_ACTIVE_ACTION_TICKETS) {
      throw new ChannelGatewayError(
        429,
        "action_ticket_queue_full",
        "Too many active channel action tickets",
      );
    }
    this.tickets.set(ticket.actionId, ticket);
    return ticket;
  }

  consume(actionId: string, consumer: ActionTicketConsumerIdentity): ChannelActionTicket {
    const nowMs = this.now();
    const faults = readActiveVitestFaults();

    if (this.db) {
      const db = this.db;
      return runInImmediateTx(db, () => {
        const row = db
          .prepare(
            `SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id, policy_epoch,
                    channel, device_binding, exp, nonce, mac, status, consumed_at
             FROM action_tickets
             WHERE ticket_id = ? AND bot_id = ?`,
          )
          .get(actionId, CHANNEL_ACTION_TICKET_BOT_ID) as SqliteChannelActionTicketRow | undefined;
        if (!row) {
          throw new ChannelGatewayError(
            404,
            "action_ticket_not_found",
            "Opaque action_id was not found",
          );
        }
        const existing = rowToChannelTicket(row);
        if (!existing) {
          throw new ChannelGatewayError(
            403,
            "action_ticket_integrity_failed",
            "Opaque action_id payload integrity check failed",
          );
        }
        if (this.explicitSigningKey) {
          const expectedMac = computeChannelTicketMac(this.signingKey, {
            ticketId: row.ticket_id,
            cardId: row.card_id,
            payloadSha256: row.payload_sha256,
            action: existing.op,
            channel: existing.provider,
            deviceBinding: row.device_binding,
            exp: row.exp,
            nonce: row.nonce,
          });
          if (!safeTextEqual(row.mac, expectedMac)) {
            throw new ChannelGatewayError(
              403,
              "action_ticket_integrity_failed",
              "Opaque action_id MAC verification failed",
            );
          }
        }
        if (faults?.disableChannelTicketSingleUseCas !== true && row.status === "consumed") {
          throw new ChannelGatewayError(
            409,
            "action_ticket_already_used",
            "Opaque action_id has already been consumed",
          );
        }
        if (row.status === "void") {
          throw new ChannelGatewayError(
            409,
            "action_ticket_voided",
            "Opaque action_id has been voided",
          );
        }
        if (
          faults?.disableChannelTicketExpiryCheck !== true &&
          isExpiredTimestamp(existing.expiresAt, nowMs)
        ) {
          db.prepare(
            "DELETE FROM action_tickets WHERE ticket_id = ? AND bot_id = ? AND status = 'pending'",
          ).run(actionId, CHANNEL_ACTION_TICKET_BOT_ID);
          throw new ChannelGatewayError(
            409,
            "action_ticket_expired",
            "Opaque action_id has expired",
          );
        }
        if (
          existing.recordId !== consumer.recordId ||
          existing.provider !== consumer.provider ||
          existing.channelId !== consumer.channelId
        ) {
          throw new ChannelGatewayError(
            403,
            "action_ticket_sender_mismatch",
            "Opaque action_id is bound to a different paired channel sender",
          );
        }
        if (consumer.allowedProjects && !consumer.allowedProjects.includes(existing.project)) {
          throw new ChannelGatewayError(
            403,
            "channel_project_denied",
            `Channel token is not permitted to approve actions for project ${existing.project}`,
          );
        }
        if (faults?.disableChannelTicketSingleUseCas !== true) {
          const cas = db
            .prepare(
              `UPDATE action_tickets
               SET status = 'consumed', consumed_at = ?
               WHERE ticket_id = ? AND bot_id = ? AND status = 'pending'`,
            )
            .run(nowMs, actionId, CHANNEL_ACTION_TICKET_BOT_ID);
          if (Number(cas.changes) !== 1) {
            throw new ChannelGatewayError(
              409,
              "action_ticket_already_used",
              "Opaque action_id has already been consumed",
            );
          }
        }
        return Object.freeze({
          ...existing,
          consumedAt: new Date(nowMs).toISOString(),
        });
      });
    }

    const existing = this.tickets.get(actionId);
    if (!existing) {
      throw new ChannelGatewayError(
        404,
        "action_ticket_not_found",
        "Opaque action_id was not found",
      );
    }
    if (faults?.disableChannelTicketSingleUseCas !== true && existing.consumedAt !== null) {
      throw new ChannelGatewayError(
        409,
        "action_ticket_already_used",
        "Opaque action_id has already been consumed",
      );
    }
    if (
      faults?.disableChannelTicketExpiryCheck !== true &&
      isExpiredTimestamp(existing.expiresAt, nowMs)
    ) {
      this.tickets.delete(actionId);
      throw new ChannelGatewayError(409, "action_ticket_expired", "Opaque action_id has expired");
    }
    if (
      existing.recordId !== consumer.recordId ||
      existing.provider !== consumer.provider ||
      existing.channelId !== consumer.channelId
    ) {
      throw new ChannelGatewayError(
        403,
        "action_ticket_sender_mismatch",
        "Opaque action_id is bound to a different paired channel sender",
      );
    }
    if (consumer.allowedProjects && !consumer.allowedProjects.includes(existing.project)) {
      throw new ChannelGatewayError(
        403,
        "channel_project_denied",
        `Channel token is not permitted to approve actions for project ${existing.project}`,
      );
    }
    const consumed: ChannelActionTicket = Object.freeze({
      ...existing,
      consumedAt: new Date(nowMs).toISOString(),
    });
    if (faults?.disableChannelTicketSingleUseCas !== true) {
      this.tickets.set(actionId, consumed);
    }
    return consumed;
  }

  get(actionId: string): ChannelActionTicket | undefined {
    const nowMs = this.now();
    if (this.db) {
      const db = this.db;
      const row = db
        .prepare(
          `SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id, policy_epoch,
                  channel, device_binding, exp, nonce, mac, status, consumed_at
           FROM action_tickets
           WHERE ticket_id = ? AND bot_id = ?`,
        )
        .get(actionId, CHANNEL_ACTION_TICKET_BOT_ID) as SqliteChannelActionTicketRow | undefined;
      if (!row || row.status === "void") return undefined;
      const parsed = rowToChannelTicket(row);
      if (!parsed) return undefined;
      if (parsed.consumedAt === null && isExpiredTimestamp(parsed.expiresAt, nowMs)) {
        db.prepare(
          "DELETE FROM action_tickets WHERE ticket_id = ? AND bot_id = ? AND status = 'pending'",
        ).run(actionId, CHANNEL_ACTION_TICKET_BOT_ID);
        return undefined;
      }
      return parsed;
    }

    const existing = this.tickets.get(actionId);
    if (!existing) return undefined;
    if (existing.consumedAt === null && isExpiredTimestamp(existing.expiresAt, nowMs)) {
      this.tickets.delete(actionId);
      return undefined;
    }
    return existing;
  }

  list(): readonly ChannelActionTicket[] {
    const nowMs = this.now();
    if (this.db) {
      const db = this.db;
      const rows = db
        .prepare(
          `SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id, policy_epoch,
                  channel, device_binding, exp, nonce, mac, status, consumed_at
           FROM action_tickets
           WHERE bot_id = ? AND status != 'void'`,
        )
        .all(CHANNEL_ACTION_TICKET_BOT_ID) as unknown as SqliteChannelActionTicketRow[];
      const active: ChannelActionTicket[] = [];
      for (const row of rows) {
        const parsed = rowToChannelTicket(row);
        if (!parsed) continue;
        if (parsed.consumedAt === null && isExpiredTimestamp(parsed.expiresAt, nowMs)) {
          db.prepare(
            "DELETE FROM action_tickets WHERE ticket_id = ? AND bot_id = ? AND status = 'pending'",
          ).run(row.ticket_id, CHANNEL_ACTION_TICKET_BOT_ID);
          continue;
        }
        active.push(parsed);
      }
      return Object.freeze(active);
    }

    for (const [id, ticket] of this.tickets.entries()) {
      if (ticket.consumedAt === null && isExpiredTimestamp(ticket.expiresAt, nowMs)) {
        this.tickets.delete(id);
      }
    }
    return Object.freeze([...this.tickets.values()]);
  }

  revoke(actionId: string): boolean {
    if (this.db) {
      const db = this.db;
      return runInImmediateTx(db, () => {
        const res = db
          .prepare(
            "UPDATE action_tickets SET status = 'void' WHERE ticket_id = ? AND bot_id = ? AND status = 'pending'",
          )
          .run(actionId, CHANNEL_ACTION_TICKET_BOT_ID);
        return Number(res.changes) === 1;
      });
    }
    const existing = this.tickets.get(actionId);
    if (!existing || existing.consumedAt !== null) return false;
    return this.tickets.delete(actionId);
  }

  voidAllPending(): number {
    if (this.db) {
      const db = this.db;
      return runInImmediateTx(db, () => {
        const res = db
          .prepare(
            "UPDATE action_tickets SET status = 'void' WHERE bot_id = ? AND status = 'pending'",
          )
          .run(CHANNEL_ACTION_TICKET_BOT_ID);
        return Number(res.changes);
      });
    }
    let voided = 0;
    for (const [id, ticket] of this.tickets.entries()) {
      if (ticket.consumedAt === null) {
        this.tickets.delete(id);
        voided += 1;
      }
    }
    return voided;
  }

  private pruneSqliteExpiredAndSettled(db: DatabaseSync, nowMs: number): void {
    const rows = db
      .prepare(
        `SELECT ticket_id, approval_id, status
         FROM action_tickets
         WHERE bot_id = ?`,
      )
      .all(CHANNEL_ACTION_TICKET_BOT_ID) as Array<{
      readonly ticket_id: string;
      readonly approval_id: string;
      readonly status: string;
    }>;
    const deleteStmt = db.prepare("DELETE FROM action_tickets WHERE ticket_id = ? AND bot_id = ?");
    let remainingNonVoid = 0;
    const consumedIds: string[] = [];
    for (const row of rows) {
      if (row.status === "void") {
        continue;
      }
      const payload = parseSerializedPayload(row.approval_id);
      if (!payload || isExpiredTimestamp(payload.expiresAt, nowMs)) {
        deleteStmt.run(row.ticket_id, CHANNEL_ACTION_TICKET_BOT_ID);
        continue;
      }
      remainingNonVoid += 1;
      if (row.status === "consumed") {
        consumedIds.push(row.ticket_id);
      }
    }
    if (remainingNonVoid >= MAX_ACTIVE_ACTION_TICKETS) {
      for (const id of consumedIds) {
        deleteStmt.run(id, CHANNEL_ACTION_TICKET_BOT_ID);
      }
    }
  }

  private pruneExpiredAndConsumed(nowMs: number): void {
    for (const [id, ticket] of this.tickets.entries()) {
      if (isExpiredTimestamp(ticket.expiresAt, nowMs)) {
        this.tickets.delete(id);
      }
    }
    if (this.tickets.size >= MAX_ACTIVE_ACTION_TICKETS) {
      for (const [id, ticket] of this.tickets.entries()) {
        if (ticket.consumedAt !== null) {
          this.tickets.delete(id);
        }
      }
    }
  }
}
